//! What a Session's event log says beyond its activity, read once from a byte offset: the check
//! runs ([`crate::checks`]) and the warnings ([`crate::warnings`]). Nothing is stored.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use time::OffsetDateTime;

use crate::activity::{normalize_path, relative_to};
use crate::checks::{self, CheckEntry, CheckRun, Evidence, Exit, Outcome, Recognised, Tool};
use crate::error::Result;
use crate::events::{Entry, HookEvent, HookKind, KilnEvent, Record, read_from};
use crate::folders::hook_folders;
use crate::live::{Live, LiveLog};
use crate::shellcmd::{self, Part, Shell, program};
use crate::warnings::{self, Affected, Touched, Warning, WarningKind, WarningState};

/// How much of an output file is read, from its end.
const OUTPUT_TAIL: u64 = 64 * 1024;
/// Older runs are forgotten.
const MAX_RUNS: usize = 200;
/// Older warnings are forgotten.
const MAX_WARNINGS: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Digest {
    /// Newest first.
    pub checks: Vec<CheckRun>,
    /// The Session, sub-agents included, has edited a file.
    pub changed_file: bool,
    /// Newest first; calls that were refused are left out.
    pub warnings: Vec<Warning>,
    /// Every file the Session edited, by path.
    pub touched: Vec<Touched>,
    /// What the card of the Session says ([`crate::live`]).
    pub live: Live,
}

/// A destructive command, with what is needed to follow its call.
#[derive(Debug, Clone)]
pub(crate) struct Noted {
    pub(crate) warning: Warning,
    /// The working tree it changes.
    pub(crate) affected: Option<Affected>,
    /// The key, and tool and input, of a call without a result yet.
    open: Option<(String, String)>,
    asked: bool,
}

/// A file the Session edited.
#[derive(Debug, Clone)]
pub(crate) struct Edited {
    pub(crate) path: String,
    /// Where the log line of the first edit starts.
    pub(crate) at: u64,
    pub(crate) latest: OffsetDateTime,
}

/// A call that has a `PreToolUse` and nothing after it yet.
#[derive(Debug, Clone)]
struct Open {
    key: String,
    /// Tool and input, for events without a `tool_use_id`.
    call: String,
    /// A permission prompt was shown for it, so it may have been refused.
    asked: bool,
    /// The folder before the call; `PostToolUse` reports the one after its `cd`.
    cwd: String,
}

/// A command moved to the background, watched through its output file.
#[derive(Debug, Clone)]
struct Background {
    task: String,
    output: PathBuf,
    parts: Vec<Part>,
    at: usize,
    checks: Vec<(usize, Recognised)>,
    /// A `Stop` no longer listed the task.
    released: bool,
}

#[derive(Debug, Clone)]
struct Run {
    check: CheckRun,
    /// Where the log line that started the run is.
    line: u64,
    repo: String,
    /// The last edit before the run started, and the files edited in `repo` since.
    since: u64,
    edited: u32,
    git_changed: bool,
    open: Option<Open>,
    background: Option<Background>,
}

/// What one finished call printed.
struct Printed {
    /// Everything that was seen, for failures.
    all: String,
    /// The part counts are read from.
    counted: String,
    truncated: bool,
}

impl Printed {
    fn new(inline: &str, file: Option<(String, bool)>) -> Self {
        let inline = checks::plain(inline);
        match file {
            Some((tail, cut)) => {
                let tail = checks::plain(&tail);
                Self {
                    all: format!("{inline}\n{tail}"),
                    counted: tail,
                    truncated: cut,
                }
            }
            None => Self {
                truncated: inline.contains("truncated]") || inline.contains("truncated ..."),
                counted: inline.clone(),
                all: inline,
            },
        }
    }
}

struct Judged {
    outcome: Outcome,
    counts: Option<checks::Counts>,
}

/// The result of `found[n]`, one of the checks in `parts`.
fn evaluate(
    parts: &[Part],
    found: &[(usize, Recognised)],
    n: usize,
    printed: &Printed,
    succeeded: Option<bool>,
    interrupted: bool,
) -> Judged {
    let (at, check) = &found[n];
    let tool = check.tool;
    let only = found.len() == 1;
    let others = || found.iter().enumerate().filter(|(i, _)| *i != n);
    let shared = others().any(|(_, (_, o))| tool.shares_counts(o.tool));
    let shows = checks::output_shows(parts, *at, tool);
    let redirected = parts.get(*at).is_some_and(|p| p.redirected);
    let cut = printed.truncated && tool.counts_in_pieces();
    let counts = (!shared && !redirected)
        .then(|| checks::counts(tool, &printed.counted))
        .flatten()
        .filter(|c| c.failed > 0 || (shows && !cut));
    let cargo = |t: Tool| matches!(t, Tool::CargoTest | Tool::Nextest | Tool::Cargo);
    let another_compile = cargo(tool) && others().any(|(_, (_, o))| cargo(o.tool));
    let compile = !another_compile
        && (check.kind != checks::CheckKind::Test || only || counts.is_some())
        && checks::printed_compile_failure(tool, &printed.all);
    let test =
        check.kind == checks::CheckKind::Test && checks::printed_test_failure(tool, &printed.all);
    let forced_zero = check.args.iter().any(|a| a == "--exit-zero");
    let exit = succeeded
        .filter(|ok| !(*ok && forced_zero))
        .map_or(Exit::NotOwn, |ok| checks::exit_of(parts, *at, ok, only));
    let outcome = checks::judge(Evidence {
        exit,
        interrupted,
        counts,
        printed_failure: compile || test,
        counts_prove: shows && !checks::error_line(&printed.all),
    });
    Judged { outcome, counts }
}

/// The last [`OUTPUT_TAIL`] bytes of a file, and whether there was more.
pub(crate) fn tail_of(path: &Path) -> Option<(String, bool)> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let from = len.saturating_sub(OUTPUT_TAIL);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.take(OUTPUT_TAIL).read_to_end(&mut bytes).ok()?;
    Some((String::from_utf8_lossy(&bytes).into_owned(), from > 0))
}

/// The `[exited with code N]` line Claude Code ends a background output file with.
fn exit_marker(output: &str) -> Option<i64> {
    let last = output.lines().rev().find(|l| !l.trim().is_empty())?;
    last.trim()
        .strip_prefix("[exited with code ")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn shell_of(tool: &str) -> Option<Shell> {
    match tool {
        "Bash" => Some(Shell::Posix),
        "PowerShell" => Some(Shell::PowerShell),
        _ => None,
    }
}

/// `dir` as an absolute forward-slash path, reading `raw` from `base`.
pub(crate) fn resolve(raw: &str, base: &str) -> String {
    let bytes = raw.as_bytes();
    let drive_form = bytes.len() >= 2
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && (bytes.len() == 2 || bytes[2] == b'/')
        && base.as_bytes().get(1) == Some(&b':');
    if drive_form {
        let letter = char::from(bytes[1]).to_ascii_uppercase();
        return normalize_path(&format!("{letter}:/{}", &raw[2..]), "", "");
    }
    normalize_path(raw, "", base)
}

pub(crate) fn folder_change(words: &[String]) -> Option<&str> {
    let name = words.first()?.to_ascii_lowercase();
    if ![
        "cd",
        "pushd",
        "set-location",
        "sl",
        "chdir",
        "push-location",
    ]
    .contains(&name.as_str())
    {
        return None;
    }
    words[1..]
        .iter()
        .find(|w| !w.starts_with('-') && !w.eq_ignore_ascii_case("/d"))
        .map(String::as_str)
}

/// The folder a tree-changing git command works in.
fn git_change(words: &[String], dir: &str) -> Option<String> {
    if program(words.first()?) != "git" {
        return None;
    }
    let mut dir = dir.to_owned();
    let mut args = words[1..].iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-C" => dir = resolve(args.next()?, &dir),
            "-c" => {
                args.next();
            }
            a if a.starts_with('-') => {}
            "checkout" | "switch" | "pull" | "merge" | "rebase" | "reset" | "restore" | "stash" => {
                return Some(dir);
            }
            _ => return None,
        }
    }
    None
}

/// A Session's digest, grown incrementally from its event log.
#[derive(Debug, Clone, Default)]
pub struct DigestTracker {
    live: LiveLog,
    root: String,
    entries: Vec<CheckEntry>,
    offset: u64,
    runs: Vec<Run>,
    repos: HashMap<String, String>,
    ended: bool,
    changed_file: bool,
    /// Where the log line of the event being taken starts.
    line: u64,
    pub(crate) warnings: Vec<Noted>,
    pub(crate) files: BTreeMap<String, Edited>,
    /// Folders the Session worked in, with when each was first seen.
    pub(crate) folders: BTreeMap<String, OffsetDateTime>,
    /// Payload folders already looked at.
    seen: HashSet<(String, String)>,
    /// Collisions with other Sessions, as of the last [`DigestCache::refreshed`].
    collisions: Vec<Warning>,
    /// Number of the last edit of each file, counted over the Session.
    edits: HashMap<String, u64>,
    edit_count: u64,
    /// The last command read, as `Pre` and `Post` carry the same one.
    parsed: Option<(String, Shell, Arc<[Part]>)>,
    shared: HashMap<String, Vec<String>>,
}

impl DigestTracker {
    /// `root` is the Session's repository root (or folder), for events without a `cwd`.
    pub fn new(root: &str, entries: Vec<CheckEntry>) -> Self {
        Self {
            root: resolve(root, ""),
            entries,
            ..Self::default()
        }
    }

    pub fn digest(&self) -> Digest {
        let mut warnings: Vec<Warning> = self
            .warnings
            .iter()
            .map(|n| &n.warning)
            .filter(|w| w.state != WarningState::NotRun)
            .chain(&self.collisions)
            .cloned()
            .collect();
        warnings.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| b.id.cmp(&a.id)));
        Digest {
            live: self.live.live(),
            changed_file: self.changed_file,
            checks: self.runs.iter().rev().map(|r| r.check.clone()).collect(),
            warnings,
            touched: self
                .files
                .iter()
                .map(|(key, f)| Touched {
                    path: f.path.clone(),
                    others: self.shared.get(key).cloned().unwrap_or_default(),
                })
                .collect(),
        }
    }

    /// True once the log says the Session is over.
    pub fn is_ended(&self) -> bool {
        self.ended
    }

    /// Reads the lines appended to `log` and looks at background output again.
    pub fn refresh(&mut self, log: &Path) -> Result<()> {
        let len = fs::metadata(log).map_or(0, |m| m.len());
        if len < self.offset {
            self.offset = 0;
            self.live = LiveLog::default();
            self.runs.clear();
            self.warnings.clear();
            self.files.clear();
            self.edits.clear();
            self.folders.clear();
            self.seen.clear();
            self.ended = false;
            self.changed_file = false;
        }
        if len > self.offset {
            let tail = read_from(log, self.offset)?;
            for (rec, at) in tail.records.iter().zip(&tail.offsets) {
                self.line = *at;
                self.push(rec);
            }
            self.offset = tail.next_offset;
        }
        self.live.read_transcript();
        self.poll();
        Ok(())
    }

    /// [`Self::push`] for a caller that reads the log itself; `at` is where its line starts.
    pub(crate) fn take(&mut self, rec: &Record, at: u64) {
        self.line = at;
        self.push(rec);
    }

    /// Looks at background output again, after [`Self::take`].
    pub(crate) fn settle(&mut self) {
        self.poll();
    }

    /// The check runs, oldest first, each with where the line that started it is.
    pub(crate) fn runs(&self) -> impl Iterator<Item = (u64, &CheckRun)> {
        self.runs.iter().map(|r| (r.line, &r.check))
    }

    /// Takes one event of the log.
    pub fn push(&mut self, rec: &Record) {
        self.live.push(rec);
        match &rec.entry {
            Entry::Kiln(
                KilnEvent::TerminalExited { .. }
                | KilnEvent::TerminalClosed
                | KilnEvent::SessionEnded { .. },
            ) => self.end(rec.ts),
            Entry::Kiln(_) => {}
            Entry::Hook(h) => {
                self.note_folders(h, rec.ts);
                self.hook(h, &rec.session, rec.ts);
            }
        }
    }

    fn note_folders(&mut self, h: &HookEvent, ts: OffsetDateTime) {
        let input = h.raw.get("tool_input");
        let file = input
            .and_then(|i| text(i, "file_path").or_else(|| text(i, "notebook_path")))
            .and_then(|p| p.rsplit_once(['/', '\\']))
            .map_or("", |(dir, _)| dir);
        let cwd = text(&h.raw, "cwd").unwrap_or("");
        if self.seen.insert((cwd.to_owned(), file.to_owned())) {
            for folder in hook_folders(&h.raw) {
                let folder = resolve(&folder.to_string_lossy(), "");
                self.folders.entry(folder).or_insert(ts);
            }
        }
    }

    fn hook(&mut self, h: &HookEvent, session: &str, ts: OffsetDateTime) {
        match &h.kind {
            HookKind::PreTool { tool, input } => {
                if let Some(shell) = shell_of(tool) {
                    self.start(h, ts, tool, input, shell);
                    self.warn(h, session, ts, tool, input, shell, WarningState::Asked);
                }
            }
            HookKind::PermissionAsk { tool, input } => {
                let call = format!("{tool}\0{input}");
                for open in self.runs.iter_mut().filter_map(|r| r.open.as_mut()) {
                    open.asked |= open.call == call;
                }
                for noted in &mut self.warnings {
                    noted.asked |= noted.open.as_ref().is_some_and(|(_, c)| *c == call);
                }
            }
            HookKind::PostTool { tool, input, .. } => {
                if let Some(shell) = shell_of(tool) {
                    self.finish(h, ts, tool, input, shell, None);
                    self.warn(h, session, ts, tool, input, shell, WarningState::Ran);
                } else {
                    self.other_tool(h, ts, tool, input);
                }
            }
            HookKind::ToolFailed {
                tool,
                input,
                error,
                interrupted,
            } => {
                if let Some(shell) = shell_of(tool) {
                    let failure = Some((error.as_str(), *interrupted));
                    self.finish(h, ts, tool, input, shell, failure);
                    self.warn(h, session, ts, tool, input, shell, WarningState::Failed);
                }
            }
            HookKind::UserPrompt { .. } => {
                self.abandon(ts, false);
                self.close_warnings(false, true);
            }
            HookKind::Stop => {
                self.abandon(ts, false);
                self.close_warnings(false, true);
                self.release(&h.raw);
            }
            HookKind::SessionStart { source } => {
                if source.as_deref() != Some("compact") {
                    self.abandon(ts, true);
                    self.close_warnings(true, false);
                }
                self.ended = false;
            }
            HookKind::SessionEnd { reason }
                if !matches!(reason.as_deref(), Some("clear" | "resume")) =>
            {
                self.end(ts);
            }
            _ => {}
        }
    }

    fn end(&mut self, ts: OffsetDateTime) {
        self.ended = true;
        self.abandon(ts, true);
        self.close_warnings(true, false);
    }

    /// Calls that will never report back. At the end of a turn that means they were refused;
    /// when the Session is cut off, only those that waited for permission are known to be.
    fn close_warnings(&mut self, subagents_too: bool, turn_ended: bool) {
        for noted in &mut self.warnings {
            if noted.open.is_none() || (noted.warning.subagent && !subagents_too) {
                continue;
            }
            noted.open = None;
            if turn_ended || noted.asked {
                noted.warning.state = WarningState::NotRun;
            }
        }
    }

    /// Notes the destructive commands of a call, or what became of the ones noted before it.
    #[allow(clippy::too_many_arguments)]
    fn warn(
        &mut self,
        h: &HookEvent,
        session: &str,
        ts: OffsetDateTime,
        tool: &str,
        input: &Value,
        shell: Shell,
        state: WarningState,
    ) {
        let Some(command) = text(input, "command") else {
            return;
        };
        let key = Self::key(h, tool, input);
        if state != WarningState::Asked {
            let mut known = false;
            for noted in &mut self.warnings {
                if noted.open.as_ref().is_some_and(|(k, _)| *k == key) {
                    noted.open = None;
                    noted.warning.state = state;
                    known = true;
                }
            }
            if known {
                return;
            }
        }
        let mut dir = self.cwd(h);
        let parts = self.parse(command, shell);
        for (i, part) in parts.iter().enumerate() {
            if let Some(to) = folder_change(&part.words) {
                dir = resolve(to, &dir);
            }
            let Some(found) = warnings::destructive(&parts, i, &dir, shell) else {
                continue;
            };
            let words = found.words_for(command);
            let open =
                (state == WarningState::Asked).then(|| (key.clone(), format!("{tool}\0{input}")));
            self.warnings.push(Noted {
                warning: Warning {
                    id: format!("{session}:{}:{i}", self.line),
                    ts,
                    session: session.to_owned(),
                    subagent: h.subagent,
                    kind: WarningKind::Destructive(found.kind),
                    command: found.command,
                    words,
                    state,
                },
                affected: found.affected,
                open,
                asked: false,
            });
            if self.warnings.len() > MAX_WARNINGS {
                self.warnings.remove(0);
            }
        }
    }

    /// Calls that will never report back.
    fn abandon(&mut self, ts: OffsetDateTime, subagents_too: bool) {
        self.runs.retain_mut(|run| {
            if run.check.subagent && !subagents_too {
                return true;
            }
            match run.open.take() {
                Some(open) if open.asked => false,
                Some(_) => {
                    run.check.outcome = Outcome::Unseen;
                    run.check.ended = Some(ts);
                    true
                }
                None => true,
            }
        });
    }

    fn release(&mut self, payload: &Value) {
        let Some(tasks) = payload.get("background_tasks").and_then(Value::as_array) else {
            return;
        };
        let running: HashSet<&str> = tasks
            .iter()
            .filter(|t| text(t, "status").is_none_or(|s| s == "running" || s == "pending"))
            .filter_map(|t| t.as_str().or_else(|| text(t, "id")))
            .collect();
        for bg in self.runs.iter_mut().filter_map(|r| r.background.as_mut()) {
            bg.released |= !running.contains(bg.task.as_str());
        }
    }

    fn other_tool(&mut self, h: &HookEvent, ts: OffsetDateTime, tool: &str, input: &Value) {
        match tool {
            "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
                let Some(raw) = text(input, "file_path")
                    .or_else(|| text(input, "notebook_path"))
                    .or_else(|| text(input, "path"))
                else {
                    return;
                };
                let path = resolve(raw, &self.cwd(h));
                self.changed_file = true;
                let file = self
                    .files
                    .entry(warnings::file_key(&path))
                    .or_insert_with(|| Edited {
                        path: path.clone(),
                        at: self.line,
                        latest: ts,
                    });
                file.latest = ts;
                self.edit_count += 1;
                let last = self.edits.insert(path.clone(), self.edit_count);
                for run in &mut self.runs {
                    let new = last.is_none_or(|n| n <= run.since);
                    if new && relative_to(&path, &run.repo).is_some() {
                        run.edited += 1;
                        run.check.changed_after = run.changed();
                    }
                }
            }
            "TaskStop" | "KillShell" | "KillBash" => {
                let Some(task) = ["task_id", "shell_id", "bash_id"]
                    .iter()
                    .find_map(|k| text(input, k))
                else {
                    return;
                };
                for run in &mut self.runs {
                    if run.background.as_ref().is_some_and(|b| b.task == task) {
                        run.background = None;
                        run.check.outcome = Outcome::Stopped;
                    }
                }
            }
            _ => {}
        }
    }

    fn cwd(&self, h: &HookEvent) -> String {
        match text(&h.raw, "cwd") {
            Some(cwd) => resolve(cwd, ""),
            None => self.root.clone(),
        }
    }

    /// The root of the repository `dir` is in.
    fn repo_of(&mut self, dir: &str) -> String {
        if let Some(repo) = self.repos.get(dir) {
            return repo.clone();
        }
        let found = Path::new(dir)
            .ancestors()
            .find(|p| !p.as_os_str().is_empty() && p.join(".git").exists())
            .map(|p| resolve(&p.to_string_lossy(), ""));
        let repo = found.unwrap_or_else(|| {
            if relative_to(dir, &self.root).is_some() {
                self.root.clone()
            } else {
                dir.to_owned()
            }
        });
        self.repos.insert(dir.to_owned(), repo.clone());
        repo
    }

    fn key(h: &HookEvent, tool: &str, input: &Value) -> String {
        text(&h.raw, "tool_use_id").map_or_else(|| format!("{tool}\0{input}"), str::to_owned)
    }

    fn parse(&mut self, command: &str, shell: Shell) -> Arc<[Part]> {
        match &self.parsed {
            Some((c, s, parts)) if c == command && *s == shell => parts.clone(),
            _ => {
                let parts: Arc<[Part]> = shellcmd::parts(command, shell).into();
                self.parsed = Some((command.to_owned(), shell, parts.clone()));
                parts
            }
        }
    }

    fn checks_in(&self, parts: &[Part]) -> Vec<(usize, Recognised)> {
        parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((i, checks::recognise(&p.words, &self.entries)?)))
            .collect()
    }

    fn new_run(
        &mut self,
        h: &HookEvent,
        ts: OffsetDateTime,
        command: &str,
        check: &Recognised,
        dir: &str,
    ) -> Run {
        let repo = self.repo_of(dir);
        let name = repo
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(&repo);
        let below = relative_to(dir, &repo)
            .filter(|b| b != ".")
            .unwrap_or_default();
        Run {
            line: self.line,
            check: CheckRun {
                started: ts,
                ended: None,
                duration: None,
                command: command.to_owned(),
                kind: check.kind,
                scope: checks::scope(name, &below, check),
                outcome: Outcome::Running,
                counts: None,
                changed_after: 0,
                subagent: h.subagent,
            },
            repo,
            since: self.edit_count,
            edited: 0,
            git_changed: false,
            open: None,
            background: None,
        }
    }

    fn add(&mut self, run: Run) {
        self.runs.push(run);
        if self.runs.len() > MAX_RUNS {
            self.runs.remove(0);
        }
    }

    fn start(
        &mut self,
        h: &HookEvent,
        ts: OffsetDateTime,
        tool: &str,
        input: &Value,
        shell: Shell,
    ) {
        let Some(command) = text(input, "command") else {
            return;
        };
        let parts = self.parse(command, shell);
        let found = self.checks_in(&parts);
        let cwd = self.cwd(h);
        let mut dir = cwd.clone();
        for (i, part) in parts.iter().enumerate() {
            if let Some(to) = folder_change(&part.words) {
                dir = resolve(to, &dir);
            }
            for (_, check) in found.iter().filter(|(at, _)| *at == i) {
                let mut run = self.new_run(h, ts, command, check, &dir);
                run.open = Some(Open {
                    key: Self::key(h, tool, input),
                    call: format!("{tool}\0{input}"),
                    asked: false,
                    cwd: cwd.clone(),
                });
                self.add(run);
            }
        }
    }

    /// Ends a call; `failure` is the error of a `PostToolUseFailure` and whether it was
    /// interrupted.
    fn finish(
        &mut self,
        h: &HookEvent,
        ts: OffsetDateTime,
        tool: &str,
        input: &Value,
        shell: Shell,
        failure: Option<(&str, bool)>,
    ) {
        let Some(command) = text(input, "command") else {
            return;
        };
        let key = Self::key(h, tool, input);
        let mut started = ts;
        let mut asked = false;
        let mut before = None;
        let mut since = self.edit_count;
        let mut edited: HashMap<String, u32> = HashMap::new();
        let mut git_changed = false;
        self.runs.retain_mut(|run| match &run.open {
            Some(open) if open.key == key => {
                started = run.check.started;
                asked = open.asked;
                before = Some(open.cwd.clone());
                since = run.since;
                edited.insert(run.repo.clone(), run.edited);
                git_changed |= run.git_changed;
                false
            }
            _ => true,
        });
        let response = h.raw.get("tool_response").cloned().unwrap_or(Value::Null);
        let (printed, succeeded, interrupted) = match failure {
            Some((error, interrupted)) => {
                let exited = error.starts_with("Exit code");
                let stopped = interrupted || error.contains("timed out");
                (
                    Printed::new(error, None),
                    (exited && !stopped).then_some(false),
                    stopped,
                )
            }
            None => {
                let inline = format!(
                    "{}\n{}",
                    text(&response, "stdout")
                        .or(response.as_str())
                        .unwrap_or(""),
                    text(&response, "stderr").unwrap_or("")
                );
                let file =
                    text(&response, "persistedOutputPath").and_then(|p| tail_of(Path::new(p)));
                let persisted_lost =
                    file.is_none() && response.get("persistedOutputPath").is_some();
                let mut printed = Printed::new(&inline, file);
                printed.truncated |= persisted_lost;
                let interrupted = response
                    .get("interrupted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let excused = response
                    .get("returnCodeInterpretation")
                    .is_some_and(|v| !v.is_null());
                let succeeded = (!interrupted && !excused).then_some(true);
                (printed, succeeded, interrupted)
            }
        };
        let background = text(&response, "backgroundTaskId");
        let output = text(&response, "backgroundOutputPath");
        let duration = h
            .raw
            .get("duration_ms")
            .and_then(Value::as_u64)
            .map(Duration::from_millis)
            .or_else(|| {
                (before.is_some() && !asked)
                    .then(|| Duration::try_from(ts - started).ok())
                    .flatten()
            });

        let parts = self.parse(command, shell);
        let found = self.checks_in(&parts);
        let mut dir = before.unwrap_or_else(|| self.cwd(h));
        let mut n = 0;
        for (i, part) in parts.iter().enumerate() {
            if let Some(to) = folder_change(&part.words) {
                dir = resolve(to, &dir);
            }
            if let Some(at) = git_change(&part.words, &dir) {
                let repo = self.repo_of(&at);
                for run in self.runs.iter_mut().filter(|r| r.repo == repo) {
                    run.git_changed = true;
                    run.check.changed_after = run.changed();
                }
            }
            while let Some((at, check)) = found.get(n).filter(|(at, _)| *at == i) {
                let mut run = self.new_run(h, started, command, check, &dir);
                run.since = since;
                run.edited = edited.get(&run.repo).copied().unwrap_or(0);
                run.git_changed = git_changed;
                run.check.changed_after = run.changed();
                if let Some(task) = background {
                    run.background = Some(Background {
                        task: task.to_owned(),
                        output: output.map(PathBuf::from).unwrap_or_default(),
                        parts: parts.to_vec(),
                        at: *at,
                        checks: found.clone(),
                        released: false,
                    });
                } else {
                    let judged = evaluate(&parts, &found, n, &printed, succeeded, interrupted);
                    run.check.outcome = judged.outcome;
                    run.check.counts = judged.counts;
                    run.check.ended = Some(ts);
                    run.check.duration = duration;
                }
                self.add(run);
                n += 1;
            }
        }
    }

    /// Looks at the output of the commands still running in the background.
    fn poll(&mut self) {
        let ended = self.ended;
        for run in &mut self.runs {
            let Some(bg) = &run.background else {
                continue;
            };
            let Some(n) = bg.checks.iter().position(|(at, _)| *at == bg.at) else {
                continue;
            };
            let Some((raw, cut)) = tail_of(&bg.output) else {
                run.check.outcome = Outcome::Unseen;
                run.background = None;
                continue;
            };
            let mut printed = Printed::new("", Some((raw, cut)));
            let code = exit_marker(&printed.counted);
            let tool = bg.checks[n].1.tool;
            let succeeded = code.map(|c| c == 0);
            let judged = evaluate(&bg.parts, &bg.checks, n, &printed, succeeded, false);
            let fail = judged.outcome == Outcome::Fail;
            let summed_up = !tool.counts_in_pieces() && judged.counts.is_some();
            let done = code.is_some() || fail || summed_up;
            if !done && !ended && !bg.released {
                continue;
            }
            let judged = if done {
                judged
            } else {
                printed.truncated = true;
                evaluate(&bg.parts, &bg.checks, n, &printed, None, false)
            };
            run.check.outcome = judged.outcome;
            run.check.counts = judged.counts;
            run.background = None;
        }
    }
}

impl Run {
    fn changed(&self) -> u32 {
        self.edited.max(u32::from(self.git_changed))
    }
}

/// The digests of the Sessions that have not ended, kept between refreshes.
#[derive(Debug, Default)]
pub struct DigestCache {
    sessions: HashMap<String, DigestTracker>,
    git: warnings::Asked,
}

impl DigestCache {
    /// The tracker of `session`, brought up to date from `log`.
    pub fn refreshed(
        &mut self,
        session: &str,
        log: &Path,
        root: &str,
        entries: &[CheckEntry],
    ) -> Result<&DigestTracker> {
        let tracker = self
            .sessions
            .entry(session.to_owned())
            .or_insert_with(|| DigestTracker::new(root, entries.to_vec()));
        if tracker.entries != entries || tracker.root != resolve(root, "") {
            *tracker = DigestTracker::new(root, entries.to_vec());
        }
        tracker.refresh(log)?;
        self.collide(session);
        Ok(&self.sessions[session])
    }

    /// Sets what `session` shares with the other cached Sessions that have not ended.
    fn collide(&mut self, session: &str) {
        let Some(mut tracker) = self.sessions.remove(session) else {
            return;
        };
        let (collisions, shared) = if tracker.is_ended() {
            (Vec::new(), HashMap::new())
        } else {
            let others = self.sessions.iter().filter(|(_, t)| !t.is_ended());
            warnings::collisions(session, &tracker, others, &mut self.git)
        };
        tracker.collisions = collisions;
        tracker.shared = shared;
        self.sessions.insert(session.to_owned(), tracker);
    }

    /// Drops the Sessions `keep` says no to.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.sessions.retain(|id, _| keep(id));
    }
}

#[cfg(test)]
mod tests;
