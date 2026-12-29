//! Kiln's code decides what each Ghost does next (ADR-0021). [`next`] is the pure decision;
//! [`Director`] gathers the facts, does what it says and saves the state after every change.
//! Call everything here off the UI thread.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::cards::{Card, CardStore};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{Entry, KilnEvent, format_ts, read_log};
use crate::github::GitHub;
use crate::index::Index;
use crate::review::exec::{Job as Process, run_job_hidden, run_job_quiet};
use crate::review::schema::{Findings, SCHEMA_JSON};
use crate::session::{SessionId, workspace_key_of};
use crate::settings::{Repo, Settings, write_atomic};
use crate::ticket_usage::{UsageCounter, record_stages};
use crate::usage::UsageStore;
use crate::workspace::Workspace;

use super::pr::{ask_every, listed, run_git};
use super::queue::{self, Candidate, Queue};
use super::run::{Job, Limits, Outcome, Prompt, Step, StepResult, new_conversation_id, run_step};
use super::stage::{Answer, Ended, Pending, Run, Stage, Todo};
use super::take;
use super::tree_card;
use super::{
    ClaudeFiles, NO, STOPPED_META, STUCK_META, YES, answer_prompt, claude_files_changed, option,
    prepare_shared, raise,
};

const STATE_VERSION: u64 = 2;
/// In the stop requests, every Ticket.
pub const EVERY: &str = "*";
/// How long one check command may take.
const CHECK_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How much of a failing check's output the fixing step gets, from the end.
const CHECK_OUTPUT_CHARS: usize = 4000;
const INTERRUPTED: &str = "You were interrupted. Go on.";

/// Every run, by Ticket.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub runs: BTreeMap<String, Run>,
}

/// What [`next`] decides from.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub on: bool,
    pub max_running: u32,
    pub stop_at_percent: u32,
    /// The share of the 5-hour limit used, by account; an account without an entry is unknown.
    pub usage: BTreeMap<Option<String>, u32>,
    pub queue: Queue,
    /// Tickets whose step has a process of this director.
    pub live: BTreeSet<String>,
    /// Tickets the user asked to stop, or [`EVERY`].
    pub stop: BTreeSet<String>,
    /// Tickets the user took over: nothing is done for them, or for work sharing their tree.
    pub taken: BTreeSet<String>,
    /// Waiting Tickets whose cards are all answered.
    pub answers: BTreeMap<String, Answer>,
    /// The time, in seconds since 1970.
    pub now: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// A new run for the Ticket, and its first step.
    Start(Candidate),
    /// The next step of a run.
    Launch(String),
    Answer(String, Answer),
    /// The process of a running step is gone.
    Lost(String),
    Stop(String),
    /// Checked and reviewed; the pull request is due.
    OpenPr(String),
    /// Time to ask GitHub about the pull request.
    Watch(String),
}

/// The accounts' limits and how many may run.
struct Slots<'a> {
    facts: &'a Facts,
    running: u32,
    claude: BTreeMap<Option<String>, u32>,
}

impl Slots<'_> {
    /// Takes a place for a step, if there is one.
    fn take(&mut self, account: &Option<String>, claude: bool) -> bool {
        if !self.facts.on || self.running >= self.facts.max_running {
            return false;
        }
        if claude {
            let busy = self.claude.get(account).copied().unwrap_or_default();
            match self.facts.usage.get(account) {
                Some(used) if *used >= self.facts.stop_at_percent => return false,
                None if busy > 0 => return false,
                _ => {}
            }
            *self.claude.entry(account.clone()).or_default() += 1;
        }
        self.running += 1;
        true
    }
}

/// What to do now. Running steps are never stopped for a limit or a blocker; no new one starts.
pub fn next(state: &State, facts: &Facts) -> Vec<Action> {
    let mut actions = Vec::new();
    let mut slots = Slots {
        facts,
        running: 0,
        claude: BTreeMap::new(),
    };
    let stop = |ticket: &str| facts.stop.contains(EVERY) || facts.stop.contains(ticket);
    for run in state.runs.values() {
        if run.running && facts.live.contains(&run.ticket) {
            slots.running += 1;
            if run.todo.uses_claude() {
                *slots.claude.entry(run.account.clone()).or_default() += 1;
            }
        }
    }
    let mut due = Vec::new();
    let held = take::held(state, &facts.taken);
    for (ticket, run) in &state.runs {
        let answer = facts
            .answers
            .get(ticket)
            .filter(|_| !run.cards.is_empty() && !run.running && !held.contains(ticket));
        if let Some(answer) = answer {
            actions.push(Action::Answer(ticket.clone(), answer.clone()));
        } else if stop(ticket) {
            if !run.stopped && !run.failed && run.todo != Todo::Watch {
                actions.push(Action::Stop(ticket.clone()));
            }
        } else if run.running {
            if !facts.live.contains(ticket) {
                actions.push(Action::Lost(ticket.clone()));
            }
        } else if held.contains(ticket) {
            continue;
        } else if run.todo == Todo::OpenPr && run.cards.is_empty() && !run.failed && !run.stopped {
            if facts.on {
                actions.push(Action::OpenPr(ticket.clone()));
            }
        } else if run.todo == Todo::Watch {
            let asked = run.asked_at != 0;
            let early = asked && facts.now - run.asked_at < ask_every(facts.now - run.pushed_at);
            // A stop on a Ticket whose commits the pull request holds is a stop on the pull request.
            let follower_stopped = state
                .runs
                .values()
                .any(|r| r.with.as_ref() == Some(ticket) && (r.stopped || stop(&r.ticket)));
            let held = run.merged || run.failed || run.stopped || run.with.is_some();
            let held = held || follower_stopped;
            if facts.on && run.number != 0 && run.cards.is_empty() && !held && !early {
                actions.push(Action::Watch(ticket.clone()));
            }
        } else if run.is_due()
            && !facts.live.contains(ticket)
            && facts.queue.allowed.contains(ticket)
            && !facts.queue.blocked.contains(ticket)
        {
            due.push(run);
        }
    }
    let mut stepping: BTreeSet<&str> = state
        .runs
        .values()
        .filter(|r| r.running || held.contains(&r.ticket))
        .filter_map(|r| r.group.as_deref())
        .collect();
    let mut working: BTreeSet<&str> = state
        .runs
        .values()
        .filter(|r| !r.failed && !matches!(r.todo, Todo::OpenPr | Todo::Watch))
        .filter_map(|r| r.group.as_deref())
        .collect();
    // Work under way goes before new work.
    for run in due {
        let group = run.group.as_deref();
        if group.is_none_or(|g| !stepping.contains(g))
            && slots.take(&run.account, run.todo.uses_claude())
        {
            stepping.extend(group);
            actions.push(Action::Launch(run.ticket.clone()));
        }
    }
    for candidate in &facts.queue.ready {
        let ticket = &candidate.ticket;
        let group = candidate.group.as_deref();
        if !state.runs.contains_key(ticket)
            && !facts.live.contains(ticket)
            && !stop(ticket)
            && !facts.taken.contains(ticket)
            && group.is_none_or(|g| !working.contains(g) && !stepping.contains(g))
            && slots.take(&candidate.account, true)
        {
            working.extend(group);
            actions.push(Action::Start(candidate.clone()));
        }
    }
    actions
}

/// Does the two things that take long, so that tests can stand in for them.
pub trait Runner: Send + Sync {
    fn step(&self, settings: &Settings, step: &Step, stop: &AtomicBool) -> Result<StepResult>;

    /// The repository's check commands, one after another; `Some` says what failed first.
    fn checks(
        &self,
        worktree: &Path,
        commands: &[String],
        stop: &AtomicBool,
    ) -> Result<Option<String>>;
}

/// Claude and the check commands for real.
pub struct Programs {
    pub ws: Workspace,
    pub dirs: Dirs,
    /// The `kiln-hook` binary.
    pub hook: PathBuf,
}

/// [`Programs`] for a director in a process without a console: no window opens for a check
/// command.
pub struct Windowless(pub Programs);

impl Runner for Windowless {
    fn step(&self, settings: &Settings, step: &Step, stop: &AtomicBool) -> Result<StepResult> {
        self.0.step(settings, step, stop)
    }

    fn checks(
        &self,
        worktree: &Path,
        commands: &[String],
        stop: &AtomicBool,
    ) -> Result<Option<String>> {
        self.0.run_checks(worktree, commands, stop, true)
    }
}

impl Runner for Programs {
    fn step(&self, settings: &Settings, step: &Step, stop: &AtomicBool) -> Result<StepResult> {
        run_step(
            &self.ws,
            &self.dirs,
            settings,
            &self.hook,
            step,
            Limits::default(),
            stop,
        )
    }

    fn checks(
        &self,
        worktree: &Path,
        commands: &[String],
        stop: &AtomicBool,
    ) -> Result<Option<String>> {
        self.run_checks(worktree, commands, stop, false)
    }
}

impl Programs {
    fn run_checks(
        &self,
        worktree: &Path,
        commands: &[String],
        stop: &AtomicBool,
        hidden: bool,
    ) -> Result<Option<String>> {
        let folder = self
            .dirs
            .agent_dir()
            .join(format!("ghost-check-{}", SessionId::generate()));
        std::fs::create_dir_all(&folder).map_err(|e| Error::io("create", &folder, e))?;
        let result = commands.iter().try_for_each(|line| {
            match check(&folder, worktree, line, stop, hidden) {
                Ok(None) => Ok(()),
                Ok(Some(failed)) => Err(Ok(failed)),
                Err(e) => Err(Err(e)),
            }
        });
        let _ = std::fs::remove_dir_all(&folder);
        match result {
            Ok(()) => Ok(None),
            Err(Ok(failed)) => Ok(Some(failed)),
            Err(Err(e)) => Err(e),
        }
    }
}

/// The words of a check command. Double quotes group; there is no shell and no other syntax.
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let (mut word, mut quoted, mut any) = (String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            c if c.is_whitespace() && !quoted => {
                if any {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        words.push(word);
    }
    words
}

fn check(
    folder: &Path,
    worktree: &Path,
    line: &str,
    stop: &AtomicBool,
    hidden: bool,
) -> Result<Option<String>> {
    let mut args = words(line);
    if args.is_empty() || stop.load(Ordering::SeqCst) {
        return Ok(None);
    }
    let program = args.remove(0);
    let empty = folder.join("stdin");
    std::fs::write(&empty, "").map_err(|e| Error::io("write", &empty, e))?;
    let pid = folder.join("pid");
    let job = Process {
        program,
        args,
        cwd: worktree.to_path_buf(),
        stdin_file: empty,
        stdout_file: folder.join("stdout"),
        stderr_file: folder.join("stderr"),
        result_file: folder.join("result"),
        pid_file: Some(pid.clone()),
        timeout_secs: CHECK_LIMIT.as_secs(),
    };
    let run = if hidden {
        run_job_hidden
    } else {
        run_job_quiet
    };
    let ran = std::thread::scope(|scope| {
        let running = scope.spawn(|| run(&job));
        while !running.is_finished() {
            if stop.load(Ordering::SeqCst) {
                crate::review::exec::kill_orphan(&pid);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        running.join()
    })
    .map_err(|_| Error::Session(format!("the check {line:?} broke down")))?;
    if ran.exit == Some(0) && !ran.timed_out {
        return Ok(None);
    }
    let how = match (&ran.error, ran.timed_out, ran.exit) {
        (Some(e), ..) => e.clone(),
        (None, true, _) => "ran into its time limit".to_owned(),
        (None, false, code) => format!(
            "exit code {}",
            code.map_or_else(|| "none".to_owned(), |c| c.to_string())
        ),
    };
    let output: String = [&job.stdout_file, &job.stderr_file]
        .iter()
        .filter_map(|p| std::fs::read(p).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .collect();
    let skip = output.chars().count().saturating_sub(CHECK_OUTPUT_CHARS);
    let tail: String = output.chars().skip(skip).collect();
    Ok(Some(format!("`{line}` failed: {how}.\n{tail}")))
}

fn findings_text(findings: &Findings) -> Option<String> {
    let lines: Vec<String> = findings
        .findings
        .iter()
        .map(|f| {
            let line = f.line.map(|l| format!(":{l}")).unwrap_or_default();
            format!(
                "- {} {}{line} {}: {} {}",
                f.severity.as_str(),
                f.file,
                f.title,
                f.detail,
                f.suggestion.as_deref().unwrap_or_default()
            )
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn review_prompt(run: &Run) -> String {
    format!(
        "Review the work on this Ticket: `git diff {}...HEAD` in this worktree. Change nothing \
         and commit nothing. Report only real problems of this change. End with one JSON object \
         of this schema and nothing else, instead of the `done` object:\n{SCHEMA_JSON}\n{}",
        run.base, run.task
    )
}

/// The saved runs.
fn state_file(dirs: &Dirs) -> PathBuf {
    dirs.usage_file().with_file_name("ghosts.json")
}

/// Why a run waits whose conversation is the removed first account's.
const FIRST_REMOVED: &str = "This run's conversation is the main account's: add the main account \
in Settings, then try again.";

fn stop_file(dirs: &Dirs) -> PathBuf {
    dirs.usage_file().with_file_name("ghosts-stop.json")
}

fn director_file(dirs: &Dirs) -> PathBuf {
    dirs.usage_file().with_file_name("ghosts-director.json")
}

fn start_file(dirs: &Dirs) -> PathBuf {
    dirs.usage_file().with_file_name("ghosts-start.json")
}

pub fn log_file(dirs: &Dirs) -> PathBuf {
    dirs.usage_file().with_file_name("ghosts.log")
}

/// The saved runs; none before the first. A file of another version is refused, not overwritten.
pub fn load_runs(dirs: &Dirs) -> Result<Vec<Run>> {
    let path = state_file(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io("read", &path, e)),
    };
    let bad = |message: String| Error::Parse {
        path: path.clone(),
        message,
    };
    let mut doc: Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
    let runs = doc["runs"].take();
    match doc["v"].as_u64() {
        Some(1) => serde_json::from_value::<BTreeMap<String, Run>>(runs)
            .map(|by_ticket| by_ticket.into_values().collect()),
        Some(STATE_VERSION) => serde_json::from_value(runs),
        _ => return Err(bad("written by another version of Kiln".to_owned())),
    }
    .map_err(|e| bad(e.to_string()))
}

/// Saves the director's own runs together with the other Workspaces' ones.
fn save_state(dirs: &Dirs, own: &State, elsewhere: &[Run]) -> Result<()> {
    let runs: Vec<&Run> = own.runs.values().chain(elsewhere).collect();
    let doc = json!({ "v": STATE_VERSION, "runs": runs });
    write_atomic(&state_file(dirs), format!("{doc:#}\n").as_bytes())
}

/// Whether nobody directs the Ghosts of this data folder right now.
pub(super) fn undirected(dirs: &Dirs) -> bool {
    OpenOptions::new()
        .read(true)
        .append(true)
        .open(state_file(dirs).with_extension("lock"))
        .map_or(true, |file| file.try_lock().is_ok())
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
enum Stop {
    Everywhere(String),
    In { workspace: String, ticket: String },
}

impl Stop {
    fn of(workspace: &str, ticket: impl Into<String>) -> Self {
        Self::In {
            workspace: workspace.to_owned(),
            ticket: ticket.into(),
        }
    }
}

fn read_stops(dirs: &Dirs) -> BTreeSet<Stop> {
    std::fs::read_to_string(stop_file(dirs))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// The Tickets, or [`EVERY`], the user asked to stop.
pub fn stop_requests(dirs: &Dirs, ws: &Workspace) -> BTreeSet<String> {
    let key = workspace_key_of(ws);
    read_stops(dirs)
        .into_iter()
        .filter_map(|stop| match stop {
            Stop::Everywhere(ticket) => Some(ticket),
            Stop::In { workspace, ticket } => (workspace == key).then_some(ticket),
        })
        .collect()
}

fn save_stop_requests(dirs: &Dirs, all: &BTreeSet<Stop>) -> Result<()> {
    write_atomic(&stop_file(dirs), json!(all).to_string().as_bytes())
}

/// Held while the stop file is read and written again, by any thread or process.
fn lock_stops(dirs: &Dirs) -> Result<File> {
    let path = stop_file(dirs).with_extension("lock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
    }
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&path)
        .map_err(|e| Error::io("open", &path, e))?;
    file.lock().map_err(|e| Error::io("lock", &path, e))?;
    Ok(file)
}

/// Asks the director, running or to be run, to stop the Ticket `ticket` or [`EVERY`].
pub fn request_stop(dirs: &Dirs, ws: Option<&Workspace>, ticket: &str) -> Result<()> {
    let _lock = lock_stops(dirs)?;
    let mut all = read_stops(dirs);
    all.insert(match ws {
        Some(ws) => Stop::of(&workspace_key_of(ws), ticket),
        None => Stop::Everywhere(ticket.to_owned()),
    });
    save_stop_requests(dirs, &all)
}

pub fn directed(dirs: &Dirs) -> Option<String> {
    let _lock = lock_stops(dirs).ok()?;
    if undirected(dirs) {
        return None;
    }
    let text = std::fs::read_to_string(director_file(dirs)).ok()?;
    let doc: Value = serde_json::from_str(&text).ok()?;
    doc["workspace"].as_str().map(str::to_owned)
}

const HANDOVER_VERSION: u64 = 1;

fn first_version() -> u64 {
    1
}

#[derive(Serialize, Deserialize)]
struct Wish {
    #[serde(default = "first_version")]
    v: u64,
    workspace: String,
    ticket: Option<String>,
}

impl Wish {
    fn is_for(&self, key: &str) -> bool {
        self.v == HANDOVER_VERSION && self.workspace == key
    }
}

fn read_wishes(dirs: &Dirs) -> Vec<Wish> {
    std::fs::read_to_string(start_file(dirs))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_wishes(dirs: &Dirs, all: &[Wish]) -> Result<()> {
    write_atomic(&start_file(dirs), json!(all).to_string().as_bytes())
}

fn remove_wishes(dirs: &Dirs, key: &str) -> Result<Vec<Option<String>>> {
    let (own, others): (Vec<Wish>, Vec<Wish>) =
        read_wishes(dirs).into_iter().partition(|w| w.is_for(key));
    if !own.is_empty() {
        save_wishes(dirs, &others)?;
    }
    Ok(own.into_iter().map(|w| w.ticket).collect())
}

pub fn request_start(dirs: &Dirs, ws: &Workspace, ticket: Option<&str>) -> Result<()> {
    let _lock = lock_stops(dirs)?;
    let mut all = read_wishes(dirs);
    all.push(Wish {
        v: HANDOVER_VERSION,
        workspace: workspace_key_of(ws),
        ticket: ticket.map(str::to_owned),
    });
    save_wishes(dirs, &all)
}

pub fn take_start_requests(dirs: &Dirs, ws: &Workspace) -> Result<Vec<Option<String>>> {
    if !start_pending(dirs, ws) {
        return Ok(Vec::new());
    }
    let _lock = lock_stops(dirs)?;
    remove_wishes(dirs, &workspace_key_of(ws))
}

pub fn start_pending(dirs: &Dirs, ws: &Workspace) -> bool {
    let key = workspace_key_of(ws);
    read_wishes(dirs).iter().any(|w| w.is_for(&key))
}

/// Takes back a stop, before a director starts. `None` takes back all. Taking one Ticket out of
/// a stop of [`EVERY`] leaves every other run and queued Ticket stopped.
pub fn take_back_stop(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    ticket: Option<&str>,
) -> Result<()> {
    let _lock = lock_stops(dirs)?;
    let mut all = read_stops(dirs);
    match ticket {
        Some(t) => {
            let key = workspace_key_of(ws);
            let everywhere = all.remove(&Stop::Everywhere(EVERY.to_owned()));
            let here = all.remove(&Stop::of(&key, EVERY));
            if everywhere || here {
                let (own, elsewhere) = load_state_of(dirs, ws)?;
                let queue = queue::read(ws, dirs, settings, &own.runs)?;
                let ready = queue.ready.into_iter().map(|c| c.ticket);
                all.extend(
                    ready
                        .chain(queue.held.into_keys())
                        .chain(own.runs.into_keys())
                        .map(|ticket| Stop::of(&key, ticket)),
                );
                if everywhere {
                    all.extend(
                        elsewhere
                            .into_iter()
                            .map(|r| Stop::of(&r.workspace, r.ticket)),
                    );
                }
            }
            all.remove(&Stop::of(&key, t));
            all.remove(&Stop::Everywhere(t.to_owned()));
        }
        None => all.clear(),
    }
    save_stop_requests(dirs, &all)
}

/// The saved runs of the Workspace `ws`, and apart from them those of other Workspaces. A run
/// from before runs named their Workspace counts as one of `ws`.
pub fn load_state_of(dirs: &Dirs, ws: &Workspace) -> Result<(State, Vec<Run>)> {
    let key = workspace_key_of(ws);
    let mut all = load_runs(dirs)?;
    for run in all.iter_mut().filter(|r| r.workspace.is_empty()) {
        run.workspace.clone_from(&key);
    }
    let (own, elsewhere): (Vec<Run>, Vec<Run>) = all.into_iter().partition(|r| r.workspace == key);
    let runs = own.into_iter().map(|r| (r.ticket.clone(), r)).collect();
    Ok((State { runs }, elsewhere))
}

/// The lines of the director's log, oldest first: `ts`, `ticket`, `stage`, `note`.
pub fn read_ghost_log(dirs: &Dirs) -> Vec<Value> {
    std::fs::read_to_string(log_file(dirs))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

pub(super) fn read_hook_change(dirs: &Dirs, run: &mut Run) {
    match claude_files_changed(dirs, &run.worktree) {
        Ok(ClaudeFiles::AsCommitted) => run.hook_change = None,
        Ok(ClaudeFiles::Changed { hooks }) => {
            run.hook_change = (!hooks.is_empty()).then(|| hooks.join(", "));
        }
        Ok(ClaudeFiles::Unsafe(_)) | Err(_) => {}
    }
}

fn note(dirs: &Dirs, run: &Run, text: &str) {
    log_line(dirs, &run.ticket, run.stage().name(), text);
}

fn log_line(dirs: &Dirs, ticket: &str, stage: &str, text: &str) {
    let line = json!({
        "ts": format_ts(OffsetDateTime::now_utc()),
        "ticket": ticket,
        "stage": stage,
        "note": text,
    });
    // The log is for the user's eyes; losing a line changes nothing.
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file(dirs))
    {
        let _ = writeln!(file, "{line}");
    }
}

/// What a step's thread sends back.
enum Done {
    Step(Result<StepResult>),
    Checks(Result<Option<String>>),
}

struct Live {
    stop: Arc<AtomicBool>,
    /// Ends a Claude step after the tool call it is in.
    finish: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// The one director of a data folder.
pub struct Director {
    ws: Workspace,
    dirs: Dirs,
    runner: Arc<dyn Runner>,
    state: State,
    /// Other Workspaces' runs: left alone, and saved as they are.
    elsewhere: Vec<Run>,
    live: BTreeMap<String, Live>,
    send: mpsc::Sender<(String, Done)>,
    receive: mpsc::Receiver<(String, Done)>,
    counter: UsageCounter,
    /// Without it, finished work stays local: nothing is pushed.
    github: Option<Arc<dyn GitHub + Send + Sync>>,
    ahead: i64,
    /// The Tickets the user holds, as read at the start of the tick.
    pub(super) taken: BTreeSet<String>,
    tree_watch: tree_card::Watch,
    _lock: File,
}

impl Director {
    /// Loads the saved runs. Fails while another director works on them.
    pub fn new(ws: Workspace, dirs: Dirs, runner: Arc<dyn Runner>) -> Result<Self> {
        let path = state_file(&dirs).with_extension("lock");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
        }
        let lock = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .map_err(|e| Error::io("open", &path, e))?;
        {
            let _stops = lock_stops(&dirs)?;
            lock.try_lock()
                .map_err(|_| Error::Session("Ghosts are already being directed".to_owned()))?;
            let key = workspace_key_of(&ws);
            let doc = json!({ "v": HANDOVER_VERSION, "workspace": key }).to_string();
            write_atomic(&director_file(&dirs), doc.as_bytes())?;
            remove_wishes(&dirs, &key)?;
        }
        let (state, elsewhere) = load_state_of(&dirs, &ws)?;
        // Saved at once, so that runs from an older file keep this Workspace.
        if !state.runs.is_empty() {
            save_state(&dirs, &state, &elsewhere)?;
        }
        let (send, receive) = mpsc::channel();
        Ok(Self {
            ws,
            dirs,
            runner,
            state,
            elsewhere,
            live: BTreeMap::new(),
            send,
            receive,
            counter: UsageCounter::default(),
            tree_watch: tree_card::Watch::default(),
            github: None,
            ahead: 0,
            taken: BTreeSet::new(),
            _lock: lock,
        })
    }

    /// Lets the director push branches and open, follow and merge their pull requests.
    pub fn with_github(mut self, github: Arc<dyn GitHub + Send + Sync>) -> Self {
        self.github = Some(github);
        self
    }

    /// Moves the director's clock forward, so that a test need not wait.
    pub fn skip(&mut self, secs: i64) {
        self.ahead += secs;
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub(super) fn elsewhere(&self) -> &[Run] {
        &self.elsewhere
    }

    pub(super) fn github(&self) -> Option<Arc<dyn GitHub + Send + Sync>> {
        self.github.clone()
    }

    pub(super) fn ws(&self) -> &Workspace {
        &self.ws
    }

    pub(super) fn dirs(&self) -> &Dirs {
        &self.dirs
    }

    pub(super) fn run_mut(&mut self, ticket: &str) -> Option<&mut Run> {
        self.state.runs.get_mut(ticket)
    }

    pub(super) fn now(&self) -> i64 {
        OffsetDateTime::now_utc().unix_timestamp() + self.ahead
    }

    pub(super) fn stop_requests(&self) -> BTreeSet<String> {
        stop_requests(&self.dirs, &self.ws)
    }

    /// Whether a step's process runs.
    pub fn busy(&self) -> bool {
        !self.live.is_empty()
    }

    /// Lets the stopped run of `ticket` go on and its failed one start over; without a Ticket,
    /// every stopped run.
    pub fn restart(&mut self, ticket: Option<&str>) -> Result<()> {
        match ticket {
            Some(t) if self.state.runs.get(t).is_some_and(|r| r.failed) => {
                self.state.runs.remove(t);
            }
            _ => {
                for run in self.state.runs.values_mut() {
                    if ticket.is_none_or(|t| t == run.ticket) {
                        run.stopped = false;
                    }
                }
            }
        }
        save_state(&self.dirs, &self.state, &self.elsewhere)
    }

    /// Takes in what ended, decides and does it. Returns what it did.
    pub fn tick(&mut self, settings: &Settings) -> Result<Vec<Action>> {
        while let Ok((ticket, done)) = self.receive.try_recv() {
            self.ended(&ticket, done, false)?;
        }
        self.follow_holds()?;
        self.watch_stages()?;
        let facts = self.facts(settings)?;
        let actions = next(&self.state, &facts);
        for action in &actions {
            self.perform(settings, action)?;
        }
        self.tree_cards(settings);
        Ok(actions)
    }

    fn tree_cards(&mut self, settings: &Settings) {
        let done = self
            .tree_watch
            .refresh(&self.dirs, &self.ws, settings, &self.state);
        if let Err(e) = done {
            log_line(&self.dirs, "", "", &format!("result cards: {e}"));
        }
    }

    /// Reads what the user holds: marks what was taken over, goes on from the worktree of what
    /// was given back, and tells the running steps of held work to finish.
    fn follow_holds(&mut self) -> Result<()> {
        self.taken = take::taken(&self.dirs, &self.ws)?;
        for ticket in self.taken.clone() {
            if let Some(run) = self.state.runs.get_mut(&ticket)
                && !run.taken
            {
                run.taken = true;
                self.save(&ticket, "taken over")?;
            }
        }
        for ticket in take::released(&self.dirs, &self.ws)? {
            let live = self.live.contains_key(&ticket);
            if let Some(run) = self.state.runs.get_mut(&ticket) {
                if run.running || live {
                    continue;
                }
                run.taken = false;
                if run.worktree.is_dir() {
                    let head = run_git(&run.worktree, &["rev-parse", "HEAD"])?;
                    let changes = run_git(&run.worktree, &["status", "--porcelain"])?;
                    run.given_back(&head, !changes.is_empty());
                }
                self.save(&ticket, "given back")?;
            }
            take::gone_on(&self.dirs, &self.ws, &ticket)?;
        }
        let held = take::held(&self.state, &self.taken);
        for (ticket, live) in &self.live {
            let held = held.contains(ticket);
            live.finish.store(held, Ordering::SeqCst);
            // Check commands are no tool calls of a conversation: they end at once.
            if held
                && self
                    .state
                    .runs
                    .get(ticket)
                    .is_some_and(|r| r.todo == Todo::Check)
            {
                live.stop.store(true, Ordering::SeqCst);
            }
        }
        Ok(())
    }

    /// Ends every running step, as when Kiln quits. The runs go on at the next start.
    pub fn shutdown(&mut self) -> Result<()> {
        for live in self.live.values() {
            live.stop.store(true, Ordering::SeqCst);
        }
        for (_, live) in std::mem::take(&mut self.live) {
            let _ = live.thread.join();
        }
        while let Ok((ticket, done)) = self.receive.try_recv() {
            self.ended(&ticket, done, true)?;
        }
        match Settings::load_from(&self.dirs) {
            Ok(settings) => self.tree_cards(&settings),
            Err(e) => log_line(&self.dirs, "", "", &format!("result cards: {e}")),
        }
        Ok(())
    }

    fn facts(&self, settings: &Settings) -> Result<Facts> {
        let cards = CardStore::new(self.dirs.cards_file()).load()?;
        let mut answers = BTreeMap::new();
        for (ticket, run) in &self.state.runs {
            if run.cards.is_empty() {
                continue;
            }
            let held: Vec<Option<&Card>> = run.cards.iter().map(|id| cards.find(id).ok()).collect();
            if held.iter().any(|c| c.is_some_and(Card::is_open)) {
                continue;
            }
            let said: Option<Vec<_>> = held.iter().map(|c| c.and_then(answer_prompt)).collect();
            let answer = said.map_or(Answer::GiveUp, |said| {
                let (texts, allow): (Vec<String>, Vec<Vec<String>>) = said.into_iter().unzip();
                Answer::Go(Pending {
                    text: texts.join("\n"),
                    allow: allow.concat(),
                })
            });
            answers.insert(ticket.clone(), answer);
        }
        let now = OffsetDateTime::now_utc();
        let mut usage = BTreeMap::new();
        // Claude reports the limit for the account in use; only the first is taken as known.
        if let Some(five) = UsageStore::load(&self.dirs.usage_file())
            .report(now)
            .limits
            .five_hour
        {
            usage.insert(None, five.used_percentage);
        }
        Ok(Facts {
            on: settings.ghosts.on,
            max_running: settings.ghosts.max_running,
            stop_at_percent: settings.ghosts.stop_at_percent,
            usage,
            queue: queue::read(&self.ws, &self.dirs, settings, &self.state.runs)?,
            live: self.live.keys().cloned().collect(),
            stop: stop_requests(&self.dirs, &self.ws),
            taken: self.taken.clone(),
            answers,
            now: self.now(),
        })
    }

    pub(super) fn save(&self, ticket: &str, text: &str) -> Result<()> {
        if let Some(run) = self.state.runs.get(ticket) {
            note(&self.dirs, run, text);
        }
        save_state(&self.dirs, &self.state, &self.elsewhere)
    }

    fn perform(&mut self, settings: &Settings, action: &Action) -> Result<()> {
        match action {
            Action::Start(candidate) => {
                let ticket = candidate.ticket.clone();
                let mut run = Run::new(&ticket);
                run.workspace = workspace_key_of(&self.ws);
                run.account.clone_from(&candidate.account);
                run.below.clone_from(&candidate.below);
                run.group.clone_from(&candidate.group);
                self.state.runs.insert(ticket.clone(), run);
                self.save(&ticket, "taken from the queue")?;
                self.launch(settings, &ticket)
            }
            Action::Launch(ticket) => self.launch(settings, ticket),
            Action::Answer(ticket, answer) => {
                let cards = CardStore::new(self.dirs.cards_file()).load()?;
                let mut goes_on = false;
                if let Some(run) = self.state.runs.get_mut(ticket) {
                    let asked = run
                        .cards
                        .iter()
                        .any(|id| cards.find(id).is_ok_and(|c| c.meta["type"] == STOPPED_META));
                    goes_on = asked && run.stopped && matches!(answer, Answer::Go(_));
                    run.stopped &= !goes_on;
                    run.answered(answer.clone());
                }
                self.save(ticket, "answered")?;
                if goes_on {
                    take_back_stop(&self.ws, &self.dirs, settings, Some(ticket))?;
                }
                Ok(())
            }
            Action::Lost(ticket) => self.lost(ticket),
            Action::Stop(ticket) => {
                if let Some(live) = self.live.get(ticket) {
                    live.stop.store(true, Ordering::SeqCst);
                }
                if let Some(run) = self.state.runs.get_mut(ticket) {
                    run.stopped = true;
                    run.running = self.live.contains_key(ticket);
                }
                self.save(ticket, "stopped")
            }
            Action::OpenPr(ticket) => match self.open_pr(settings, ticket) {
                Ok(()) => Ok(()),
                Err(e) => {
                    self.card(ticket, &e.to_string())?;
                    self.save(ticket, "no pull request")
                }
            },
            Action::Watch(ticket) => match self.follow(settings, ticket) {
                Ok(()) => Ok(()),
                Err(e) => self.save(ticket, &format!("could not follow the pull request: {e}")),
            },
        }
    }

    fn lost(&mut self, ticket: &str) -> Result<()> {
        let Some(run) = self.state.runs.get_mut(ticket) else {
            return Ok(());
        };
        let again = run.lost();
        // A conversation in which Claude did anything is one to resume.
        if let Some(conversation) = run.launching.take()
            && let Some(session) = &run.session
            && read_log(&self.dirs.events_dir().join(format!("{session}.jsonl")))
                .is_ok_and(|t| t.records.iter().any(|r| matches!(r.entry, Entry::Hook(_))))
        {
            if run.todo == Todo::Review {
                run.review = Some(conversation);
            } else {
                run.conversation = Some(conversation);
            }
        }
        if !again {
            let why = "Its process was gone twice without a word.";
            self.card(ticket, why)?;
        }
        self.save(ticket, "process gone")
    }

    /// Holds the run with a card that asks whether to try again.
    fn card(&mut self, ticket: &str, why: &str) -> Result<()> {
        let Some(run) = self.state.runs.get_mut(ticket) else {
            return Ok(());
        };
        let session = run
            .session
            .as_deref()
            .and_then(|s| SessionId::parse(s).ok())
            .unwrap_or_else(SessionId::generate);
        let card = raise(
            &self.ws,
            &self.dirs,
            (&session, ticket),
            format!("The Ghost on {ticket} is stuck. Try again?"),
            why.to_owned(),
            json!({ "type": STUCK_META }),
            vec![
                option(YES, "Try again", "Goes on where it was."),
                option(NO, "Leave it", "The worktree stays as it is."),
            ],
        )?;
        run.running = false;
        run.cards = vec![card];
        Ok(())
    }

    fn launch(&mut self, settings: &Settings, ticket: &str) -> Result<()> {
        match self.spawn(settings, ticket) {
            Ok(()) => self.save(ticket, "step started"),
            Err(e) => {
                self.card(ticket, &e.to_string())?;
                self.save(ticket, "could not start")
            }
        }
    }

    fn spawn(&mut self, settings: &Settings, ticket: &str) -> Result<()> {
        let lower = self.state.runs.get(ticket).and_then(|r| {
            let below = self.state.runs.get(r.below.as_ref()?)?;
            r.worktree.as_os_str().is_empty().then_some(below)
        });
        let merged = lower.is_some_and(|l| l.merged);
        let from = match lower {
            Some(l) if !l.merged => Some(listed(self, l)?.branch),
            _ => None,
        };
        let Some(run) = self.state.runs.get_mut(ticket) else {
            return Ok(());
        };
        if run.worktree.as_os_str().is_empty() {
            if merged {
                run.below = None;
            }
            let work = prepare_shared(
                &self.ws,
                &self.dirs,
                settings,
                ticket,
                from.as_deref(),
                run.group.as_deref(),
            )?;
            // Where the branch started, also when it is shared: the review covers every commit
            // that would be pushed.
            run.base = work.worktree.base;
            run.worktree = work.worktree.path;
            run.repo = work.repo.path;
            run.account = work.account;
            run.task = work.task;
        }
        // Again, right before the step: the label or the file may have changed since the facts.
        let file = {
            let mut index = Index::open(&self.ws, &self.dirs)?;
            index.sync()?;
            crate::ticket::Ticket::read(&index.resolve(ticket)?.path)?
        };
        if !crate::ticket::is_agent_ready(&self.dirs, &self.ws, &file) {
            return Err(Error::Session(format!(
                "{ticket} is not allowed for Ghosts"
            )));
        }
        let repo = settings
            .repos
            .iter()
            .find(|r| r.path == run.repo)
            .cloned()
            .unwrap_or_else(|| Repo {
                path: run.repo.clone(),
                ..Repo::default()
            });
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let finish = Arc::new(AtomicBool::new(false));
        let runner = Arc::clone(&self.runner);
        let send = self.send.clone();
        let name = ticket.to_owned();
        run.running = true;
        run.mark = None;
        let thread = if run.todo == Todo::Check {
            run.session = None;
            let (worktree, commands) = (run.worktree.clone(), repo.checks.clone());
            std::thread::spawn(move || {
                let done = Done::Checks(runner.checks(&worktree, &commands, &flag));
                // The director is gone only when Kiln is.
                let _ = send.send((name, done));
            })
        } else {
            let (job, known, first) = match run.todo {
                Todo::Review => (Job::Review, run.review.clone(), review_prompt(run)),
                Todo::Fix => {
                    let failures = run.failures.clone().unwrap_or_default();
                    let text = format!("Fix only this, then commit:\n{failures}");
                    let first = format!("{}\n{text}", run.task);
                    (Job::Fix(run.round), run.conversation.clone(), first)
                }
                _ => (Job::Build, run.conversation.clone(), run.task.clone()),
            };
            // A conversation is only ever used with its account. One made on the first account
            // waits while that is removed: a review is not moved to another either, or the next
            // fix would look for the builder's conversation there.
            let made = run.conversation.is_some() || run.review.is_some();
            if made && run.account.is_none() && settings.first_account_removed {
                return Err(Error::Session(FIRST_REMOVED.to_owned()));
            }
            let prompt = match known {
                Some(conversation) => {
                    let (text, allow) = match (&run.pending, &run.failures) {
                        (Some(p), _) => (p.text.clone(), p.allow.clone()),
                        // Also after an interruption: the conversation may not have them.
                        (None, Some(f)) if run.todo == Todo::Fix => {
                            (format!("Fix only this, then commit:\n{f}"), Vec::new())
                        }
                        _ => (INTERRUPTED.to_owned(), Vec::new()),
                    };
                    run.launching = Some(conversation.clone());
                    Prompt::Resume {
                        conversation,
                        text,
                        allow,
                    }
                }
                None => {
                    // The account of a run taken before the first one was removed.
                    run.account = crate::accounts::serving(settings, run.account.as_deref())?;
                    let conversation = new_conversation_id()?;
                    run.launching = Some(conversation.clone());
                    Prompt::Named {
                        conversation,
                        task: first,
                    }
                }
            };
            let id = SessionId::generate();
            run.session = Some(id.to_string());
            let step = Step {
                ticket: name.clone(),
                worktree: run.worktree.clone(),
                repo,
                account: run.account.clone(),
                job,
                prompt,
                id: Some(id),
                first_account: None,
                finish: Arc::clone(&finish),
            };
            let settings = settings.clone();
            std::thread::spawn(move || {
                let done = Done::Step(runner.step(&settings, &step, &flag));
                let _ = send.send((name, done));
            })
        };
        let live = Live {
            stop,
            finish,
            thread,
        };
        self.live.insert(ticket.to_owned(), live);
        Ok(())
    }

    fn ended(&mut self, ticket: &str, done: Done, quitting: bool) -> Result<()> {
        // Checks that were told to stop say nothing: some did not run, or were killed.
        let mut stopped = quitting || crate::process_trees::ending();
        if let Some(live) = self.live.remove(ticket) {
            stopped |= live.stop.load(Ordering::SeqCst);
            let _ = live.thread.join();
        }
        self.watch(ticket)?;
        self.book(ticket)?;
        let Some(run) = self.state.runs.get_mut(ticket) else {
            return Ok(());
        };
        let review = run.todo == Todo::Review;
        run.launching = None;
        read_hook_change(&self.dirs, run);
        let ended = match done {
            Done::Checks(_) if stopped || run.stopped => Ended::Stopped,
            Done::Checks(Ok(failed)) => Ended::Checked(failed),
            Done::Step(Ok(result)) => {
                if result.ran {
                    let conversation = Some(result.conversation);
                    if review {
                        run.review = conversation;
                    } else {
                        run.conversation = conversation;
                    }
                }
                if let Outcome::Done(report) | Outcome::NotDone { report, .. } = &result.outcome {
                    run.problems.clone_from(&report.problems);
                }
                match result.outcome {
                    Outcome::Done(report) if run.todo == Todo::Build => Ended::Built {
                        title: report.title,
                        body: report.body,
                    },
                    Outcome::Done(_) => Ended::Fixed,
                    Outcome::Reviewed(findings) => Ended::Reviewed(findings_text(&findings)),
                    Outcome::Blocked(cards) => Ended::Cards(cards),
                    Outcome::NotDone { card, .. }
                    | Outcome::NoAutoMode { card }
                    | Outcome::TimedOut { card }
                    | Outcome::Failed { card, .. } => Ended::Cards(vec![card]),
                    Outcome::TooManyRounds { card } => Ended::TooManyRounds(card),
                    Outcome::Stopped => Ended::Stopped,
                }
            }
            Done::Checks(Err(e)) | Done::Step(Err(e)) => {
                self.card(ticket, &e.to_string())?;
                return self.save(ticket, "step broke down");
            }
        };
        run.ended(ended);
        if review && run.todo == Todo::OpenPr {
            run.reviewed = run_git(&run.worktree, &["rev-parse", "HEAD"]).unwrap_or_default();
        }
        self.save(ticket, "step ended")
    }

    /// The tokens a Session used so far, by model.
    fn used(&mut self, session: &str) -> Result<Option<crate::ticket_usage::ModelTokens>> {
        let mut index = Index::open(&self.ws, &self.dirs)?;
        index.sync()?;
        if let Ok(settings) = Settings::load_from(&self.dirs) {
            let _ = index.sync_sessions(&self.dirs, &settings.external_prefixes);
        }
        let sessions = index.sessions()?;
        Ok(self
            .counter
            .session_total(&self.ws, &self.dirs, &sessions, session))
    }

    fn watch_stages(&mut self) -> Result<()> {
        let live: Vec<String> = self.live.keys().cloned().collect();
        for ticket in live {
            self.watch(&ticket)?;
        }
        Ok(())
    }

    /// Takes in the builder's `kiln stage`.
    fn watch(&mut self, ticket: &str) -> Result<()> {
        let Some(run) = self.state.runs.get(ticket) else {
            return Ok(());
        };
        let Some(session) = run.session.clone() else {
            return Ok(());
        };
        if run.todo != Todo::Build || run.implementing {
            return Ok(());
        }
        let log = self.dirs.events_dir().join(format!("{session}.jsonl"));
        let said = read_log(&log).is_ok_and(|t| {
            t.records
                .iter()
                .any(|r| matches!(r.entry, Entry::Kiln(KilnEvent::GhostStage)))
        });
        if !said {
            return Ok(());
        }
        let total = self
            .used(&session)?
            .map_or(0, |m| m.values().map(crate::usage::Tokens::total).sum());
        if let Some(run) = self.state.runs.get_mut(ticket) {
            run.now_implementing(total);
        }
        self.save(ticket, "changes code")
    }

    /// Books the tokens of the step that ended, also into the Session's usage record.
    fn book(&mut self, ticket: &str) -> Result<()> {
        let Some(session) = self.state.runs.get(ticket).and_then(|r| r.session.clone()) else {
            return Ok(());
        };
        let Some(models) = self.used(&session)? else {
            return Ok(());
        };
        let total = models.values().map(crate::usage::Tokens::total).sum();
        let Some(run) = self.state.runs.get_mut(ticket) else {
            return Ok(());
        };
        let stage: Stage = run.work_stage();
        let split = run.count(stage, total);
        record_stages(&self.ws, &session, ticket, &models, &split)
    }
}

impl Drop for Director {
    fn drop(&mut self) {
        // Nothing to report to; the state of the last change is saved.
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoRunner;

    impl Runner for NoRunner {
        fn step(&self, _: &Settings, _: &Step, _: &AtomicBool) -> Result<StepResult> {
            Err(Error::Session("no step".to_owned()))
        }

        fn checks(&self, _: &Path, _: &[String], _: &AtomicBool) -> Result<Option<String>> {
            Ok(None)
        }
    }

    fn scratch(tmp: &Path) -> (Workspace, Dirs) {
        let ws = Workspace::init(tmp.join("ws"), "kiln").expect("workspace");
        (ws, Dirs::new(tmp.join("config"), tmp.join("data")))
    }

    #[test]
    fn a_new_director_shows_the_lock_only_once_it_can_name_its_workspace() {
        let tmp = tempfile::tempdir().expect("temp");
        let (ws, dirs) = scratch(tmp.path());
        let stops = stop_file(&dirs).with_extension("lock");
        std::fs::create_dir_all(&stops).expect("a stop lock that cannot be opened");
        let directing = state_file(&dirs).with_extension("lock");
        std::fs::create_dir_all(directing.parent().expect("parent")).expect("state dir");
        let held = File::create(&directing).expect("director lock");
        held.try_lock().expect("lock");
        let Err(error) = Director::new(ws.clone(), dirs.clone(), Arc::new(NoRunner)) else {
            panic!("a director started without the stop lock");
        };
        let said = error.to_string();
        assert!(
            said.contains(&stops.display().to_string()),
            "the director lock was tried before the stop lock was taken: {said}"
        );
        drop(held);
        std::fs::remove_dir(&stops).expect("remove");
        assert!(Director::new(ws, dirs, Arc::new(NoRunner)).is_ok());
    }

    #[test]
    fn a_start_names_its_version_and_a_newer_one_is_left() {
        let tmp = tempfile::tempdir().expect("temp");
        let (ws, dirs) = scratch(tmp.path());
        request_start(&dirs, &ws, Some("kiln-1")).expect("wish");
        let file = std::fs::read_to_string(start_file(&dirs)).expect("read");
        let written: Value = serde_json::from_str(&file).expect("json");
        assert_eq!(written[0]["v"], 1);
        let key = workspace_key_of(&ws);
        let entries = json!([
            { "workspace": key, "ticket": "kiln-1" },
            { "v": 2, "workspace": key, "ticket": "kiln-2" },
        ]);
        std::fs::write(start_file(&dirs), entries.to_string()).expect("write");
        let taken = take_start_requests(&dirs, &ws).expect("take");
        assert_eq!(taken, [Some("kiln-1".to_owned())]);
        assert!(!start_pending(&dirs, &ws));
        let _director = Director::new(ws, dirs.clone(), Arc::new(NoRunner)).expect("director");
        let said = std::fs::read_to_string(director_file(&dirs)).expect("read");
        let said: Value = serde_json::from_str(&said).expect("json");
        assert_eq!(said["v"], 1);
    }

    fn candidate(ticket: &str) -> Candidate {
        Candidate {
            ticket: ticket.into(),
            priority: None,
            created: OffsetDateTime::UNIX_EPOCH,
            account: None,
            repo: PathBuf::from("one"),
            below: None,
            group: None,
        }
    }

    fn facts(tickets: &[&str]) -> Facts {
        let mut facts = Facts {
            on: true,
            max_running: 3,
            stop_at_percent: 80,
            usage: BTreeMap::from([(None, 10)]),
            ..Facts::default()
        };
        facts.queue.ready = tickets.iter().map(|t| candidate(t)).collect();
        facts.queue.allowed = tickets.iter().map(|t| (*t).to_owned()).collect();
        facts
    }

    fn started(actions: &[Action]) -> usize {
        actions
            .iter()
            .filter(|a| matches!(a, Action::Start(_) | Action::Launch(_)))
            .count()
    }

    #[test]
    fn limits() {
        let none = State::default();
        let mut f = facts(&["T-1", "T-2", "T-3", "T-4"]);
        assert_eq!(started(&next(&none, &f)), 3, "max_running, one repository");
        f.usage.insert(None, 80);
        assert_eq!(started(&next(&none, &f)), 0, "at the limit");
        f.usage.clear();
        assert_eq!(started(&next(&none, &f)), 1, "unknown limit");
        f.on = false;
        assert_eq!(started(&next(&none, &f)), 0);
    }

    #[test]
    fn a_stop_on_a_follower_holds_the_pull_request() {
        let mut state = State::default();
        for ticket in ["T-1", "T-2"] {
            let mut run = Run::new(ticket);
            run.todo = Todo::Watch;
            run.number = 7;
            state.runs.insert(ticket.into(), run);
        }
        state.runs.get_mut("T-2").unwrap().with = Some("T-1".into());
        let mut f = facts(&[]);
        assert_eq!(next(&state, &f), [Action::Watch("T-1".into())]);
        f.stop.insert("T-2".into());
        assert!(next(&state, &f).is_empty());
    }

    #[test]
    fn blockers_stops_and_lost_processes() {
        let mut state = State::default();
        let mut run = Run::new("T-1");
        run.running = true;
        state.runs.insert("T-1".into(), run);
        let mut f = facts(&["T-1"]);
        f.queue.blocked.insert("T-1".into());
        f.live.insert("T-1".into());
        assert!(next(&state, &f).is_empty(), "a running step is left");
        f.live.clear();
        assert_eq!(next(&state, &f), [Action::Lost("T-1".into())]);
        state.runs.get_mut("T-1").unwrap().running = false;
        assert!(next(&state, &f).is_empty(), "blocked: no new step");
        f.queue.blocked.clear();
        assert_eq!(next(&state, &f), [Action::Launch("T-1".into())]);
        f.stop.insert(EVERY.into());
        assert_eq!(next(&state, &f), [Action::Stop("T-1".into())]);
    }

    #[test]
    fn no_sequence_of_facts_gives_two_runs_for_one_ticket() {
        let tickets = ["T-1", "T-2", "T-3"];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut roll = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..200 {
            let mut state = State::default();
            let mut live = BTreeSet::new();
            for _ in 0..200 {
                let mut f = facts(&tickets);
                f.max_running = 1 + roll(4) as u32;
                f.on = roll(5) > 0;
                if roll(3) == 0 {
                    f.usage.clear();
                }
                for t in tickets {
                    if roll(5) == 0 {
                        f.queue.blocked.insert(t.into());
                    }
                    if roll(20) == 0 {
                        f.stop.insert(t.into());
                    }
                    // A process ends, or vanishes without a word.
                    if roll(3) == 0 && live.remove(t) {
                        let run: &mut Run = state.runs.get_mut(t).unwrap();
                        match roll(4) {
                            0 => run.ended(Ended::Checked(Some("x".into()))),
                            1 => run.ended(Ended::Cards(vec!["c".into()])),
                            2 => run.ended(Ended::Fixed),
                            _ => {}
                        }
                    }
                    if roll(3) == 0 {
                        let answer = Answer::Go(Pending {
                            text: "go".into(),
                            allow: Vec::new(),
                        });
                        f.answers.insert(t.into(), answer);
                    }
                }
                f.live.clone_from(&live);
                let mut seen = BTreeSet::new();
                for action in next(&state, &f) {
                    match action {
                        Action::Start(c) => {
                            assert!(!state.runs.contains_key(&c.ticket));
                            assert!(seen.insert(c.ticket.clone()) && live.insert(c.ticket.clone()));
                            let mut run = Run::new(&c.ticket);
                            run.running = true;
                            state.runs.insert(c.ticket, run);
                        }
                        Action::Launch(t) => {
                            assert!(seen.insert(t.clone()) && live.insert(t.clone()));
                            state.runs.get_mut(&t).unwrap().running = true;
                        }
                        Action::Answer(t, a) => state.runs.get_mut(&t).unwrap().answered(a),
                        Action::Lost(t) => {
                            state.runs.get_mut(&t).unwrap().lost();
                        }
                        Action::Stop(t) => state.runs.get_mut(&t).unwrap().stopped = true,
                        Action::OpenPr(_) | Action::Watch(_) => {}
                    }
                }
                assert!(live.len() <= 4);
            }
        }
    }

    #[test]
    fn stops_asked_for_at_once_are_all_kept() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(dir.path().join("config"), dir.path().join("data"));
        let ws = Workspace::init(dir.path().join("ws"), "kiln").unwrap();
        for round in 0..50 {
            let both = std::sync::Barrier::new(2);
            std::thread::scope(|s| {
                for ticket in ["T-1", "T-2"] {
                    let (both, dirs) = (&both, &dirs);
                    s.spawn(move || {
                        both.wait();
                        request_stop(dirs, None, ticket).unwrap();
                    });
                }
            });
            assert_eq!(stop_requests(&dirs, &ws).len(), 2, "round {round}");
            take_back_stop(&ws, &dirs, &Settings::default(), None).unwrap();
        }
    }

    #[test]
    fn check_commands_are_split_without_a_shell() {
        assert_eq!(
            words(r#"cargo  test -- "a b" """#),
            ["cargo", "test", "--", "a b", ""]
        );
    }
}
