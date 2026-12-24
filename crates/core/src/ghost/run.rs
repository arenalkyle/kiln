//! One step of a Ghost: one `claude -p` process in its worktree, its stream read to the end and
//! turned into an [`Outcome`]. Whatever cannot be read becomes a card, not a guess. The step is a
//! Session of its own; a later step resumes the conversation.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{NO, PERMISSION_META, STUCK_META, YES, option, raise};
use crate::accounts;
use crate::cards::{CardStore, DECISION_META};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::KilnEvent;
use crate::review::exec::{kill_pid_tree, resolve_program};
use crate::session::{Binding, PreparedSession, SessionId, StartOptions, prepare_session_opts};
use crate::settings::{Repo, Settings};
use crate::workspace::Workspace;

/// Rounds of fixing before the Ghost asks the user.
pub const MAX_FIX_ROUNDS: u32 = 3;
/// Longest pull request body, in words.
pub const BODY_WORDS: usize = 120;
const TITLE_CHARS: usize = 100;
const TICK: Duration = Duration::from_millis(100);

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
            Self::Build | Self::Fix(_) => "Bash,Read,Edit,Write,Grep,Glob,Skill",
            Self::Review => "Bash,Read,Grep,Glob,Skill",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// A new conversation with this task.
    Task(String),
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
        let exact = |s: &&str| !s.contains(['*', '\n', '"']);
        match self.tool.as_str() {
            "Bash" => self.subject().filter(exact).map(|s| format!("Bash({s})")),
            "Edit" | "Write" => self.subject().filter(exact).map(|s| format!("Edit({s})")),
            "Read" => self.subject().filter(exact).map(|s| format!("Read({s})")),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Done(Report),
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
}

impl Stream {
    /// Takes one line; what is not a known event is skipped.
    pub fn feed(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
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
fn new_conversation_id() -> Result<String> {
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
    plugin: &Path,
    mcp: Option<&Path>,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--setting-sources",
        "project,local",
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
    if matches!(step.prompt, Prompt::Task(_)) {
        args.extend(["--session-id".to_owned(), conversation.to_owned()]);
    }
    args.extend([
        "--plugin-dir".to_owned(),
        plugin.to_string_lossy().into_owned(),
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
        if stop.load(Ordering::Relaxed) {
            break End::Stopped;
        }
        if started.elapsed() >= limits.step {
            break End::TimedOut;
        }
        if let Some(status) = child.try_wait()? {
            break End::Exited(status.code());
        }
    };
    if !matches!(ended, End::Exited(_)) {
        end(&mut child, limits.grace);
    }
    while let Ok(line) = out.recv_timeout(Duration::from_secs(2)) {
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
        Prompt::Task(task) => (new_conversation_id()?, None, format!("/kiln:ghost {task}")),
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
    let prepared = prepare_session_opts(ws, dirs, settings, hook, binding, &step.worktree, &opts)?;
    let run = (|| {
        let plugin = super::write_plugin(dirs)?;
        let folder = prepared
            .spawn
            .env
            .iter()
            .find(|(k, _)| k == accounts::ENV_CLAUDE_DIR && step.account.is_some())
            .map(|(_, v)| PathBuf::from(v));
        let mcp = super::mcp_config(
            dirs,
            &step.repo,
            &step.worktree,
            folder.as_deref(),
            step.first_account.as_ref(),
        )?;
        let args = step_args(step, settings, &conversation, &plugin, mcp.as_deref());
        let ran = follow(&prepared, &args, &text, limits, stop);
        if let Some(mcp) = mcp {
            let _ = std::fs::remove_file(mcp);
        }
        ran.map_err(|e| Error::Session(format!("cannot run Claude: {e}")))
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
