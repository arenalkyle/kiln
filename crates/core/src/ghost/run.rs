//! One step of a Ghost: one `claude -p` process in its worktree, its stream read to the end and
//! turned into an [`Outcome`]. Whatever cannot be read becomes a card, not a guess. The step is a
//! Session of its own; a later step resumes the conversation.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
#[cfg(not(windows))]
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{NO, PERMISSION_META, STUCK_META, YES, option, raise};
use crate::accounts;
use crate::cards::{CardStore, DECISION_META};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::KilnEvent;
use crate::process_trees::Live;
use crate::review::exec::{kill_pid_tree, resolve_program};
use crate::review::extract::extract;
use crate::review::schema::Findings;
use crate::session::{Binding, PreparedSession, SessionId, StartOptions, prepare_session_opts};
use crate::settings::{Repo, Settings};
use crate::workspace::Workspace;

/// Rounds of fixing before the Ghost asks the user.
pub const MAX_FIX_ROUNDS: u32 = 3;
/// Longest pull request body, in words.
pub const BODY_WORDS: usize = 120;
const TITLE_CHARS: usize = 100;
const TICK: Duration = Duration::from_millis(100);
/// How often the descendants of a step's process are listed.
const NOTE_EVERY: Duration = Duration::from_millis(500);

/// What a step is for. It picks the model and the tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Build,
    /// Fixing what checks or a review found, in the builder's conversation; rounds count from 1.
    Fix(u32),
    Review,
}

impl Job {
    fn model(self, settings: &Settings) -> &str {
        match self {
            Self::Build | Self::Fix(_) => &settings.models.build,
            Self::Review => &settings.models.review,
        }
    }

    fn tools(self) -> &'static str {
        match self {
            Self::Build | Self::Fix(_) => "Bash,Read,Edit,Write,Grep,Glob,Skill,Agent",
            Self::Review => "Bash,Read,Grep,Glob,Skill",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// A new conversation with this task.
    Task(String),
    /// The same, with the conversation's id chosen by the caller.
    Named { conversation: String, task: String },
    /// The conversation goes on with `text`; `allow` are permission rules for this step only.
    Resume {
        conversation: String,
        text: String,
        allow: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub struct Step {
    pub ticket: String,
    pub worktree: PathBuf,
    pub repo: Repo,
    pub account: Option<String>,
    pub job: Job,
    pub prompt: Prompt,
    /// The Session's id; `None` makes one.
    pub id: Option<SessionId>,
    /// `None` takes it from Kiln's environment.
    pub first_account: Option<accounts::First>,
    /// Set to end the step once the tool call it is in is done, as for taking over.
    pub finish: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub step: Duration,
    /// Between the gentle end and the kill.
    pub grace: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            step: Duration::from_secs(60 * 60),
            grace: Duration::from_secs(10),
        }
    }
}

/// The last thing a Ghost says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub done: bool,
    pub title: String,
    pub body: String,
    pub problems: Vec<String>,
}

/// Something auto mode refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Denial {
    pub tool: String,
    pub input: Value,
}

impl Denial {
    fn subject(&self) -> Option<&str> {
        ["command", "file_path"]
            .into_iter()
            .find_map(|k| self.input[k].as_str())
    }

    /// What the card shows.
    pub fn text(&self) -> String {
        match self.subject() {
            Some(s) => format!("{}: {s}", self.tool),
            None => self.tool.clone(),
        }
    }

    /// The `--allowedTools` rule for exactly this; `None` where no rule can be that narrow.
    pub fn rule(&self) -> Option<String> {
        let subject = self.subject().filter(|s| {
            !s.trim().is_empty() && !s.contains(['*', '\n', '\r', '"']) && parens_pair(s)
        })?;
        // A rule for a folder would cover everything in it.
        if self.tool != "Bash" && (subject.ends_with(['/', '\\']) || Path::new(subject).is_dir()) {
            return None;
        }
        match self.tool.as_str() {
            // A backslash before a parenthesis or another backslash is read as an escape.
            "Bash" => ["\\(", "\\)", "\\\\"]
                .iter()
                .all(|e| !subject.contains(e))
                .then(|| format!("Bash({subject})"))
                .filter(|_| !subject.ends_with('\\')),
            "Edit" | "Write" => path_pattern(subject).map(|p| format!("Edit({p})")),
            "Read" => path_pattern(subject).map(|p| format!("Read({p})")),
            _ => None,
        }
    }
}

/// Whether every parenthesis has its partner. `--allowedTools` splits its value at commas and
/// spaces outside parentheses, so `true), Bash, Read(x` would allow all of Bash.
fn parens_pair(s: &str) -> bool {
    s.chars()
        .try_fold(0u32, |depth, c| match c {
            '(' => Some(depth + 1),
            ')' => depth.checked_sub(1),
            _ => Some(depth),
        })
        .is_some_and(|depth| depth == 0)
}

/// The absolute file `path` as a pattern of Claude's `Read` and `Edit` rules: `//` starts at the
/// filesystem root and a Windows drive is its first folder (`//c/...`). `None` for a path that
/// is not absolute (a rule would match it elsewhere too) or has characters of the pattern syntax.
pub(super) fn path_pattern(path: &str) -> Option<String> {
    if path.contains(['?', '[', ']', '{', '}']) || path.ends_with(' ') {
        return None;
    }
    match path.as_bytes() {
        [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic() => Some(format!(
            "//{}{}",
            char::from(drive.to_ascii_lowercase()),
            path[2..].replace('\\', "/")
        )),
        [b'/', second, ..] if *second != b'/' && !path.contains('\\') => Some(format!("/{path}")),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Done(Report),
    /// What a review step found.
    Reviewed(Findings),
    /// Cards wait for the user; their answers resume the conversation.
    Blocked(Vec<String>),
    /// Not done, and a card says so.
    NotDone {
        report: Report,
        card: String,
    },
    /// Claude did not run in auto mode, so the step was ended.
    NoAutoMode {
        card: String,
    },
    TooManyRounds {
        card: String,
    },
    TimedOut {
        card: String,
    },
    /// No readable end: a crash, an error or output that is not what was asked.
    Failed {
        why: String,
        card: String,
    },
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepResult {
    pub session: SessionId,
    /// What a later step resumes.
    pub conversation: String,
    /// Claude ran in `conversation`, so a later step can resume it.
    pub ran: bool,
    pub outcome: Outcome,
    /// Tokens the first request read.
    pub first_request_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// What the stream of `--output-format stream-json` said.
#[derive(Debug, Clone, Default)]
pub struct Stream {
    pub mode: Option<String>,
    pub denials: Vec<Denial>,
    /// The final text and whether it is an error.
    pub result: Option<(String, bool)>,
    pub first_request_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    /// The tool calls without a result yet.
    calls: BTreeSet<String>,
}

impl Stream {
    /// Whether the conversation is under way and no tool call is.
    pub fn between_calls(&self) -> bool {
        self.mode.is_some() && self.calls.is_empty()
    }

    fn follow_calls(&mut self, v: &Value) {
        let (key, kind) = match v["type"].as_str() {
            Some("assistant") => ("id", "tool_use"),
            Some("user") => ("tool_use_id", "tool_result"),
            _ => return,
        };
        let content = v["message"]["content"].as_array().into_iter().flatten();
        for id in content
            .filter(|c| c["type"] == kind)
            .filter_map(|c| c[key].as_str())
        {
            if kind == "tool_use" {
                self.calls.insert(id.to_owned());
            } else {
                self.calls.remove(id);
            }
        }
    }

    /// Takes one line; what is not a known event is skipped.
    pub fn feed(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        self.follow_calls(&v);
        match v["type"].as_str() {
            Some("system") if v["subtype"] == "init" => {
                self.mode = v["permissionMode"].as_str().map(str::to_owned);
            }
            Some("assistant") if self.first_request_tokens.is_none() => {
                let usage = &v["message"]["usage"];
                let sum: u64 = [
                    "input_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                ]
                .iter()
                .filter_map(|k| usage[*k].as_u64())
                .sum();
                self.first_request_tokens = (sum > 0).then_some(sum);
            }
            Some("result") => {
                let error = v["is_error"].as_bool().unwrap_or(false) || v["subtype"] != "success";
                let text = v["result"]
                    .as_str()
                    .or_else(|| v["subtype"].as_str())
                    .unwrap_or_default();
                self.result = Some((text.to_owned(), error));
                self.output_tokens = v["usage"]["output_tokens"].as_u64();
                self.denials = v["permission_denials"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|d| {
                        Some(Denial {
                            tool: d["tool_name"].as_str()?.to_owned(),
                            input: d["tool_input"].clone(),
                        })
                    })
                    .collect();
            }
            _ => {}
        }
    }
}

/// The report in the Ghost's last message: its last JSON object with `done`, fenced or not.
pub fn parse_report(text: &str) -> Option<Report> {
    let end = text.rfind('}')?;
    let v = text[..end]
        .match_indices('{')
        .filter_map(|(at, _)| serde_json::from_str::<Value>(&text[at..=end]).ok())
        .find(|v| v["done"].is_boolean())?;
    let string = |k: &str| v[k].as_str().unwrap_or_default().trim().to_owned();
    let body = string("body");
    let body = match body.split_whitespace().nth(BODY_WORDS) {
        Some(_) => body
            .split_whitespace()
            .take(BODY_WORDS)
            .collect::<Vec<_>>()
            .join(" "),
        None => body,
    };
    Some(Report {
        done: v["done"].as_bool()?,
        title: string("title").chars().take(TITLE_CHARS).collect(),
        body,
        problems: v["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .collect(),
    })
}

/// A random version 4 UUID, which `--session-id` asks for.
pub(super) fn new_conversation_id() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| Error::Session(format!("no random bytes: {e}")))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// The arguments after the ones the Session brings (`--settings`, `--resume`). Permissions are
/// never skipped: what would ask is refused.
pub fn step_args(
    step: &Step,
    settings: &Settings,
    conversation: &str,
    rules: &Path,
    mcp: Option<&Path>,
    sources: &str,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--setting-sources",
        sources,
        "--permission-mode",
        "auto",
        "--permission-prompts",
        "none",
        "--strict-mcp-config",
        "--tools",
        step.job.tools(),
        "--model",
        step.job.model(settings),
    ]
    .map(str::to_owned)
    .to_vec();
    if matches!(step.prompt, Prompt::Task(_) | Prompt::Named { .. }) {
        args.extend(["--session-id".to_owned(), conversation.to_owned()]);
    }
    args.extend([
        "--append-system-prompt-file".to_owned(),
        rules.to_string_lossy().into_owned(),
    ]);
    if let Some(mcp) = mcp {
        args.extend([
            "--mcp-config".to_owned(),
            mcp.to_string_lossy().into_owned(),
        ]);
    }
    if let Prompt::Resume { allow, .. } = &step.prompt
        && !allow.is_empty()
    {
        args.push("--allowedTools".to_owned());
        args.extend(allow.iter().cloned());
    }
    args
}

/// How the process ended.
enum End {
    Exited(Option<i32>),
    Stopped,
    TimedOut,
    NoAutoMode,
}

/// Asks the process and its children to end.
fn ask_to_end(pid: u32) {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("taskkill");
        c.args(["/PID", &pid.to_string(), "/T"])
            .creation_flags(0x0800_0000);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("kill");
        c.args(["-TERM", "--", &format!("-{pid}")]);
        c
    };
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The process and everything it starts, killed when dropped: a command it left in the
/// background must not outlive the step, however the step ends.
struct Tree {
    live: Live,
    #[cfg(windows)]
    job: win::Handle,
    #[cfg(not(windows))]
    group: u32,
    /// Descendants seen so far, by pid and start time: one that left the group (`setsid`, a
    /// detached tool shell) is found again by these.
    #[cfg(not(windows))]
    seen: Seen,
}

#[cfg(not(windows))]
type Seen = Arc<Mutex<std::collections::HashSet<(u32, u64)>>>;

impl Tree {
    fn of(child: &Child) -> Self {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            let job = win::job_with(child.as_raw_handle());
            let handle = job as usize;
            Tree {
                live: Live::add(child.id(), move || win::terminate(handle as win::Handle)),
                job,
            }
        }
        #[cfg(not(windows))]
        {
            let group = child.id();
            let seen = Seen::default();
            let noted = Arc::clone(&seen);
            Tree {
                live: Live::add(group, move || {
                    note_descendants(group, &noted);
                    kill_group(group, &noted);
                }),
                group,
                seen,
            }
        }
    }

    /// Takes note of who descends from the process; call it while that one is not reaped. A
    /// child whose parent ended between two calls is not found this way. The job object needs
    /// none of this.
    fn note(&mut self) {
        #[cfg(not(windows))]
        note_descendants(self.group, &self.seen);
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.live.end(|| {
            #[cfg(windows)]
            win::end(self.job);
            #[cfg(not(windows))]
            kill_group(self.group, &self.seen);
        });
    }
}

#[cfg(not(windows))]
fn note_descendants(group: u32, seen: &Seen) {
    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    let rows = running();
    let mut roots: Vec<u32> = rows
        .iter()
        .filter(|(pid, _, start)| seen.contains(&(*pid, *start)))
        .map(|(pid, ..)| *pid)
        .collect();
    roots.push(group);
    seen.extend(descendants(&rows, roots));
}

#[cfg(not(windows))]
fn kill_group(group: u32, seen: &Seen) {
    kill_pid_tree(group);
    // Only a process with the same pid and start time as noted is killed.
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    let left: Vec<(u32, u64)> = seen.iter().copied().collect();
    crate::processes::signal(&left, None);
}

/// Every process as its pid, its parent's and its start time.
#[cfg(not(windows))]
fn running() -> Vec<(u32, u32, u64)> {
    let mut system = sysinfo::System::new();
    system.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        sysinfo::ProcessRefreshKind::new(),
    );
    system
        .processes()
        .values()
        .filter_map(|p| Some((p.pid().as_u32(), p.parent()?.as_u32(), p.start_time())))
        .collect()
}

/// Everything below `roots`, without the roots themselves, as pid and start time.
#[cfg(any(not(windows), test))]
fn descendants(rows: &[(u32, u32, u64)], mut roots: Vec<u32>) -> Vec<(u32, u64)> {
    let mut found: Vec<(u32, u64)> = Vec::new();
    while let Some(root) = roots.pop() {
        for &(pid, parent, start) in rows {
            if parent == root && pid > 1 && !found.iter().any(|f| f.0 == pid) {
                found.push((pid, start));
                roots.push(pid);
            }
        }
    }
    found
}

/// A job object holds the children of a process that has already ended, which `taskkill /T`
/// cannot find.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> Handle;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, code: u32) -> i32;
        fn CloseHandle(object: Handle) -> i32;
        fn SetInformationJobObject(job: Handle, class: i32, info: *const c_void, len: u32) -> i32;
    }

    /// `JOBOBJECT_BASIC_LIMIT_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        process_time: i64,
        job_time: i64,
        flags: u32,
        min_working_set: usize,
        max_working_set: usize,
        active_processes: u32,
        affinity: usize,
        priority: u32,
        scheduling: u32,
    }

    /// `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io: [u64; 6],
        process_memory: usize,
        job_memory: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }

    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;

    /// A new job holding `process`, which ends with its last handle: also when Kiln dies.
    pub fn job_with(process: Handle) -> Handle {
        let mut limits = ExtendedLimits::default();
        limits.basic.flags = KILL_ON_JOB_CLOSE;
        // SAFETY: null attributes and name are allowed; `limits` is the layout the class asks
        // for, with its size; `process` is a live child's handle, and failure of any call leaves
        // a job that holds nothing or does not end with its handle.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            SetInformationJobObject(
                job,
                EXTENDED_LIMIT_INFORMATION,
                (&raw const limits).cast(),
                u32::try_from(size_of::<ExtendedLimits>()).unwrap_or_default(),
            );
            AssignProcessToJobObject(job, process);
            job
        }
    }

    #[cfg(test)]
    #[test]
    fn closing_the_job_ends_its_processes() {
        use std::os::windows::io::AsRawHandle;
        let mut child = std::process::Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let job = job_with(child.as_raw_handle());
        // SAFETY: the one handle of `job`, closed once, as when Kiln dies.
        unsafe { CloseHandle(job) };
        let since = std::time::Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(since.elapsed().as_secs() < 10, "still running");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    pub fn terminate(job: Handle) {
        // SAFETY: `job` came from `job_with` and is not closed yet; a null handle only fails.
        unsafe { TerminateJobObject(job, 1) };
    }

    /// Ends every process of the job and closes it.
    pub fn end(job: Handle) {
        terminate(job);
        // SAFETY: the one handle of `job`, closed once; a null handle only fails.
        unsafe { CloseHandle(job) };
    }
}

/// A gentle end, then after `grace` a kill of the process and its children.
fn end(child: &mut Child, grace: Duration) {
    ask_to_end(child.id());
    let since = Instant::now();
    while since.elapsed() < grace && matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(TICK);
    }
    kill_pid_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// Lines of a pipe, read on a thread so that a silent process cannot hold the step.
fn lines(pipe: impl Read + Send + 'static) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut pipe = BufReader::new(pipe);
        let mut buf = Vec::new();
        while pipe.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
            if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                break;
            }
            buf.clear();
        }
    });
    rx
}

/// Runs the process to its end, the limit or the stop.
fn follow(
    prepared: &PreparedSession,
    args: &[String],
    prompt: &str,
    limits: Limits,
    stop: &AtomicBool,
    finish: &AtomicBool,
) -> std::io::Result<(End, Stream, String)> {
    let spawn = &prepared.spawn;
    let mut cmd = Command::new(resolve_program(
        spawn.program.as_deref().unwrap_or("claude"),
    ));
    cmd.args(&spawn.args)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &spawn.cwd {
        cmd.current_dir(cwd);
    }
    for name in &spawn.env_remove {
        cmd.env_remove(name);
    }
    cmd.envs(spawn.env.iter().map(|(k, v)| (k, v)));
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let mut child = cmd.spawn()?;
    let mut tree = Tree::of(&child);
    let mut noted = Instant::now();
    if let Some(mut stdin) = child.stdin.take() {
        let prompt = prompt.to_owned();
        std::thread::spawn(move || {
            let _ = stdin.write_all(prompt.as_bytes());
        });
    }
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(std::io::Error::other("no pipes"));
    };
    let (out, err) = (lines(out), lines(err));
    let mut stream = Stream::default();
    let started = Instant::now();
    let not_auto = |s: &Stream| s.mode.as_deref().is_some_and(|m| m != "auto");
    let mut ended = loop {
        match out.recv_timeout(TICK) {
            Ok(line) => stream.feed(&line),
            Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(TICK),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if not_auto(&stream) {
            break End::NoAutoMode;
        }
        if stop.load(Ordering::Relaxed)
            || (finish.load(Ordering::Relaxed) && stream.between_calls())
        {
            break End::Stopped;
        }
        if started.elapsed() >= limits.step {
            break End::TimedOut;
        }
        if noted.elapsed() >= NOTE_EVERY {
            tree.note();
            noted = Instant::now();
        }
        if let Some(status) = child.try_wait()? {
            break End::Exited(status.code());
        }
    };
    if !matches!(ended, End::Exited(_)) {
        tree.note();
        end(&mut child, limits.grace);
    }
    if matches!(ended, End::Exited(_)) && crate::process_trees::ending() {
        ended = End::Stopped;
    }
    drop(tree);
    // Bounded: a process that left the tree may hold the pipe and go on writing.
    let drain = Instant::now();
    while drain.elapsed() < Duration::from_secs(5) {
        let Ok(line) = out.recv_timeout(Duration::from_secs(2)) else {
            break;
        };
        stream.feed(&line);
    }
    // A process that exits at once is over before its first line is read.
    if matches!(ended, End::Exited(_)) && not_auto(&stream) {
        ended = End::NoAutoMode;
    }
    let mut error = String::new();
    while let Ok(line) = err.try_recv() {
        error.push_str(&line);
    }
    Ok((ended, stream, error))
}

/// A card that the Ghost cannot go on; yes tries again.
fn stuck(
    ws: &Workspace,
    dirs: &Dirs,
    id: &SessionId,
    step: &Step,
    conversation: &str,
    why: &str,
) -> Result<String> {
    raise(
        ws,
        dirs,
        (id, &step.ticket),
        format!("The Ghost on {} is stuck. Try again?", step.ticket),
        why.to_owned(),
        json!({ "type": STUCK_META, "conversation": conversation }),
        vec![
            option(YES, "Try again", "Resumes the Ghost where it ended."),
            option(NO, "Leave it", "The worktree stays as it is."),
        ],
    )
}

fn ask_permission(
    ws: &Workspace,
    dirs: &Dirs,
    id: &SessionId,
    step: &Step,
    conversation: &str,
    denials: &[Denial],
) -> Result<String> {
    let mut asked: Vec<String> = denials.iter().map(Denial::text).collect();
    asked.dedup();
    let mut allow: Vec<String> = denials.iter().filter_map(Denial::rule).collect();
    allow.dedup();
    let body = format!(
        "Auto mode refused:\n\n{}",
        asked
            .iter()
            .map(|a| format!("- `{a}`"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    raise(
        ws,
        dirs,
        (id, &step.ticket),
        format!("Allow the Ghost on {} what was refused?", step.ticket),
        body,
        json!({
            "type": PERMISSION_META,
            "conversation": conversation,
            "asked": asked,
            "allow": allow,
        }),
        vec![
            option(
                YES,
                "Allow once",
                "Resumes the Ghost, allowed for that step.",
            ),
            option(
                NO,
                "Do not allow",
                "Resumes the Ghost, told to go on without.",
            ),
        ],
    )
}

/// The open decision cards the Session raised.
fn open_cards(dirs: &Dirs, id: &SessionId) -> Result<Vec<String>> {
    let log = CardStore::new(dirs.cards_file()).load()?;
    Ok(log
        .open()
        .filter(|c| c.session.as_ref() == Some(id) && c.meta["type"] == DECISION_META)
        .map(|c| c.id.clone())
        .collect())
}

/// Turns how the process ended and what it said into the step's outcome, raising its cards.
fn judge(
    ws: &Workspace,
    dirs: &Dirs,
    id: &SessionId,
    step: &Step,
    conversation: &str,
    (ended, stream, error): (End, Stream, String),
) -> Result<Outcome> {
    let card = |why: &str| stuck(ws, dirs, id, step, conversation, why);
    match ended {
        End::Stopped => return Ok(Outcome::Stopped),
        End::TimedOut => {
            let card = card("The step ran into its time limit.")?;
            return Ok(Outcome::TimedOut { card });
        }
        End::NoAutoMode => {
            let card = card(&format!(
                "Auto mode is not available for the model of this job: Claude runs in {:?}. A \
                 Ghost never skips permissions.",
                stream.mode.as_deref().unwrap_or_default()
            ))?;
            return Ok(Outcome::NoAutoMode { card });
        }
        End::Exited(_) => {}
    }
    let mut cards = open_cards(dirs, id)?;
    if step.job == Job::Review && cards.is_empty() {
        let text = stream.result.as_ref().filter(|(_, error)| !error);
        if let Some(Ok((findings, _))) = text.map(|(t, _)| extract(None, t)) {
            return Ok(Outcome::Reviewed(findings));
        }
    }
    let report = stream
        .result
        .as_ref()
        .filter(|(_, error)| !error)
        .and_then(|(text, _)| parse_report(text));
    let done = report.as_ref().is_some_and(|r| r.done);
    if !done && !stream.denials.is_empty() {
        cards.push(ask_permission(
            ws,
            dirs,
            id,
            step,
            conversation,
            &stream.denials,
        )?);
    }
    if !cards.is_empty() {
        return Ok(Outcome::Blocked(cards));
    }
    Ok(match report {
        // A review that says `done` instead would be started again for ever.
        Some(report) if report.done && step.job == Job::Review => {
            let why = "The review ended without its findings.".to_owned();
            Outcome::Failed {
                card: card(&why)?,
                why,
            }
        }
        Some(report) if report.done => Outcome::Done(report),
        Some(report) => {
            let why = format!("Not done.\n\n- {}", report.problems.join("\n- "));
            Outcome::NotDone {
                card: card(&why)?,
                report,
            }
        }
        None => {
            let End::Exited(code) = ended else {
                return Ok(Outcome::Stopped);
            };
            let why = match &stream.result {
                Some((text, true)) => format!("Claude reported an error: {text}"),
                Some(_) => "The Ghost ended without its JSON object.".to_owned(),
                None => format!(
                    "Claude ended without a result (exit code {}). {}",
                    code.map_or_else(|| "none".to_owned(), |c| c.to_string()),
                    error.trim()
                ),
            };
            let why: String = why.chars().take(1000).collect();
            Outcome::Failed {
                card: card(&why)?,
                why,
            }
        }
    })
}

/// A file of one step, removed when the step is over, however it ends. Only the user can read it
/// (Unix), and it is locked while the step runs, so that [`sweep`] leaves it.
struct StepFile {
    path: PathBuf,
    _lock: File,
}

impl StepFile {
    fn create(path: PathBuf, text: &str) -> Result<Self> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let tmp = path.with_file_name(format!(".{name}.tmp"));
        let write = || -> std::io::Result<File> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&tmp)?.write_all(text.as_bytes())?;
            // A handle that reads: on Windows one that writes would keep some readers out.
            let lock = File::open(&tmp)?;
            lock.lock_shared()?;
            std::fs::rename(&tmp, &path)?;
            Ok(lock)
        };
        match write() {
            Ok(lock) => Ok(Self { path, _lock: lock }),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(Error::io("write", &path, e))
            }
        }
    }
}

impl Drop for StepFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Removes the step files that a Kiln which died left behind: those nobody holds a lock on.
fn sweep(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // A file that is being written has no lock yet.
        let old_tmp = name.starts_with(".ghost-")
            && name.ends_with(".tmp")
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() > 60));
        let step_file = name.starts_with("ghost-") && name.ends_with(".json");
        if (step_file || old_tmp) && File::open(entry.path()).is_ok_and(|f| f.try_lock().is_ok()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Runs one step to its end. It blocks for as long as the step takes: give it a thread of its
/// own. Setting `stop` ends it.
pub fn run_step(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    hook: &Path,
    step: &Step,
    limits: Limits,
    stop: &AtomicBool,
) -> Result<StepResult> {
    let id = step.id.clone().unwrap_or_else(SessionId::generate);
    let (conversation, resume, text) = match &step.prompt {
        Prompt::Task(task) => (new_conversation_id()?, None, task.clone()),
        Prompt::Named { conversation, task } => (conversation.clone(), None, task.clone()),
        Prompt::Resume {
            conversation, text, ..
        } => (
            conversation.clone(),
            Some(conversation.clone()),
            text.clone(),
        ),
    };
    let result = |outcome, stream: &Stream| StepResult {
        session: id.clone(),
        conversation: conversation.clone(),
        ran: stream.mode.is_some(),
        outcome,
        first_request_tokens: stream.first_request_tokens,
        output_tokens: stream.output_tokens,
    };
    if let Job::Fix(round) = step.job
        && round > MAX_FIX_ROUNDS
    {
        let why = format!("{MAX_FIX_ROUNDS} rounds of fixing did not settle it.");
        let card = stuck(ws, dirs, &id, step, &conversation, &why)?;
        return Ok(result(Outcome::TooManyRounds { card }, &Stream::default()));
    }
    let opts = StartOptions {
        id: Some(id.clone()),
        resume,
        account: step.account.clone(),
        first_account: step.first_account.clone(),
        ghost: true,
        ..StartOptions::default()
    };
    let binding = Binding::Ticket(step.ticket.clone());
    let mut prepared =
        prepare_session_opts(ws, dirs, settings, hook, binding, &step.worktree, &opts)?;
    let folder = prepared
        .spawn
        .env
        .iter()
        .find(|(k, _)| k == accounts::ENV_CLAUDE_DIR && step.account.is_some())
        .map(|(_, v)| PathBuf::from(v));
    let first = step.first_account.as_ref();
    sweep(&dirs.agent_dir());
    // What keeps the step from running: something a Ghost may have written that the step would
    // load or run, or the user's `deny` rules being in a file that cannot be read.
    let refused = |why: String| -> Result<StepResult> {
        prepared.failed(&why);
        let card = stuck(ws, dirs, &id, step, &conversation, &why)?;
        Ok(result(Outcome::Failed { why, card }, &Stream::default()))
    };
    let sources = match super::claude_files_changed(dirs, &step.worktree) {
        Ok(super::ClaudeFiles::AsCommitted) => "user,project,local",
        Ok(super::ClaudeFiles::Changed { .. }) => "user",
        Ok(super::ClaudeFiles::Unsafe(why)) => return refused(why),
        Err(e) => return refused(e.to_string()),
    };
    let text_of_settings =
        match super::settings_json(hook, &step.worktree, folder.as_deref(), first) {
            Ok(made) => made,
            Err(e) => return refused(e.to_string()),
        };
    let mcp = super::mcp_config(dirs, &step.repo, &step.worktree, folder.as_deref(), first);
    let mcp = match mcp {
        Ok(Ok(mcp)) => mcp,
        Ok(Err(why)) => return refused(why),
        Err(e) => {
            prepared.failed(&e.to_string());
            return Err(e);
        }
    };
    // Keeps `cmd` shims, such as `npx.cmd`, from running a program of the worktree.
    prepared
        .spawn
        .env
        .push(("NoDefaultCurrentDirectoryInExePath".into(), "1".into()));
    let text = super::without_mentions(&text);
    let run = (|| {
        let file = StepFile::create(super::settings_file(dirs, &id), &text_of_settings)?;
        let rules = super::write_rules(dirs)?;
        let mcp = mcp
            .as_deref()
            .map(|t| StepFile::create(dirs.agent_dir().join(format!("ghost-mcp-{id}.json")), t))
            .transpose()?;
        let mcp_path = mcp.as_ref().map(|f| f.path.as_path());
        let args = step_args(step, settings, &conversation, &rules, mcp_path, sources);
        let ran = follow(&prepared, &args, &text, limits, stop, &step.finish)
            .map_err(|e| Error::Session(format!("cannot run Claude: {e}")));
        drop(file);
        ran
    })();
    let ran = match run {
        Ok(ran) => ran,
        Err(e) => {
            prepared.failed(&e.to_string());
            return Err(e);
        }
    };
    let reason = match &ran.0 {
        End::Exited(_) => "ghost step over",
        End::Stopped => "stopped",
        End::TimedOut => "time limit",
        End::NoAutoMode => "no auto mode",
    };
    prepared.record(&KilnEvent::SessionEnded {
        reason: reason.into(),
    });
    let stream = ran.1.clone();
    let outcome = judge(ws, dirs, &id, step, &conversation, ran)?;
    Ok(result(outcome, &stream))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn a_model_change_reaches_the_next_step() {
        use std::path::{Path, PathBuf};

        let step = super::Step {
            ticket: "T-1".into(),
            worktree: PathBuf::from("worktree"),
            repo: crate::settings::Repo::default(),
            account: None,
            job: super::Job::Review,
            prompt: super::Prompt::Task("Review".into()),
            id: None,
            first_account: None,
            finish: Default::default(),
        };
        let mut settings = crate::settings::Settings::default();
        for model in ["haiku", "opus"] {
            settings.models.review = model.into();
            let args = super::step_args(&step, &settings, "c", Path::new("rules"), None, "user");
            let at = args.iter().position(|a| a == "--model").unwrap();
            assert_eq!(args[at + 1], model);
        }
    }

    #[test]
    fn a_stream_is_between_calls_once_every_call_has_its_result() {
        let mut stream = super::Stream::default();
        assert!(!stream.between_calls());
        stream.feed(r#"{"type":"system","subtype":"init","permissionMode":"auto"}"#);
        assert!(stream.between_calls());
        let call = |id: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}"}}]}}}}"#
            )
        };
        stream.feed(&call("a"));
        stream.feed(&call("b"));
        for (id, between) in [("a", false), ("b", true)] {
            stream.feed(&format!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}"}}]}}}}"#
            ));
            assert_eq!(stream.between_calls(), between);
        }
    }

    #[test]
    fn descendants_are_found_through_the_parents() {
        let rows = [(1, 0, 1), (10, 1, 2), (11, 10, 3), (12, 11, 4), (13, 1, 5)];
        let mut found = super::descendants(&rows, vec![10]);
        found.sort_unstable();
        assert_eq!(found, [(11, 3), (12, 4)]);
    }

    #[test]
    fn ending_all_kills_a_started_tree_and_its_child() {
        use std::process::{Command, Stdio};

        use crate::process_trees::{self, tests as trees};

        let dir = tempfile::tempdir().unwrap();
        let (program, args) = trees::beating(dir.path());
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let mut child = cmd.spawn().unwrap();
        let tree = super::Tree::of(&child);
        trees::wait_for_beat(dir.path());
        assert!(trees::holds(child.id()));

        process_trees::end_all();

        let since = std::time::Instant::now();
        while child.try_wait().unwrap().is_none() {
            assert!(since.elapsed().as_secs() < 5, "still running");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(trees::beat_has_stopped(dir.path()));
        drop(tree);
        assert!(!trees::holds(child.id()));
    }
}
