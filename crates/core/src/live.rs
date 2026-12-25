//! What a live Session card says (docs/FORMATS.md, "Session card"): what was asked, why and what
//! the agent does, its plan, the permission it waits for, the files it changed and its final
//! message. Derived from the event log and the transcript it names, never stored, and without a
//! model call: the only program started is git, for the changed files.
//!
//! [`crate::digest::DigestTracker`] feeds it the log, so each log is read once.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::activity::context_for;
use crate::attention::tool_label;
use crate::checks::CheckRun;
use crate::clock::Clock;
use crate::digest::Digest;
use crate::error::Result;
use crate::events::{Entry, HookEvent, HookKind, KilnEvent, Record};
use crate::git::report::{SessionDiff, session_diff};
use crate::index::Index;
use crate::result::TRANSCRIPT_TAIL;
use crate::session::{SessionRecord, SessionState};
use crate::warnings::{Touched, Warning, file_key};

/// Longest prompt kept, in characters.
pub const ASKED_CHARS: usize = 400;
/// Longest of the texts in [`Live::why`], in characters.
pub const WHY_CHARS: usize = 600;
/// How many texts [`Live::why`] keeps.
pub const WHY_TEXTS: usize = 3;
/// The changed files of a running Session are read at most this often.
pub const CHANGED_EVERY: Duration = Duration::from_secs(5);
/// Open calls kept at most; older ones are forgotten.
const MAX_OPEN: usize = 64;

/// The parts of a card that the logs give.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Live {
    /// The last prompt the user sent to the main agent.
    pub asked: Option<String>,
    /// What the agent wrote since that prompt, oldest first. Empty once it has finished.
    pub why: Vec<String>,
    pub doing: Option<Doing>,
    pub plan: Vec<PlanItem>,
    pub permission: Option<Permission>,
    /// The final message of the turn, until the next prompt.
    pub finished: Option<String>,
    /// The agent's turn is over.
    pub idle: bool,
    /// The agent conversation this Session resumed.
    pub resumed_from: Option<String>,
}

/// The open tool calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Doing {
    /// The main agent's latest open call.
    pub text: Option<String>,
    /// Open calls of sub-agents.
    pub subagent_calls: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanState {
    Pending,
    InProgress,
    Done,
}

impl PlanState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Done => "done",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "pending" => Some(Self::Pending),
            "in_progress" => Some(Self::InProgress),
            "completed" => Some(Self::Done),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanItem {
    pub text: String,
    pub state: PlanState,
}

/// A permission the agent asked for and nothing has happened since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permission {
    pub tool: String,
    /// The whole command or path, never shortened.
    pub text: String,
    pub subagent: bool,
}

#[derive(Debug, Clone)]
struct Call {
    key: String,
    /// The `agent_id` of a sub-agent; `None` for the main agent.
    agent: Option<String>,
    label: String,
}

#[derive(Debug, Clone)]
struct Planned {
    /// The task ID of `TaskCreate`; empty for `TodoWrite`.
    id: String,
    item: PlanItem,
}

/// The transcript, read as far as `offset`.
#[derive(Debug, Clone, Default)]
struct Transcript {
    path: PathBuf,
    offset: Option<u64>,
    texts: VecDeque<(Option<OffsetDateTime>, String)>,
}

/// A card's state, grown event by event.
#[derive(Debug, Clone, Default)]
pub(crate) struct LiveLog {
    asked: Option<String>,
    asked_at: Option<OffsetDateTime>,
    open: Vec<Call>,
    plan: Vec<Planned>,
    permission: Option<(Option<String>, Permission)>,
    finished: Option<String>,
    idle: bool,
    resumed_from: Option<String>,
    transcript: Transcript,
}

impl LiveLog {
    pub(crate) fn push(&mut self, rec: &Record) {
        match &rec.entry {
            Entry::Kiln(KilnEvent::SessionStarted { resumed_from, .. }) => {
                self.resumed_from.clone_from(resumed_from);
            }
            Entry::Kiln(
                KilnEvent::TerminalExited { .. }
                | KilnEvent::TerminalClosed
                | KilnEvent::SessionEnded { .. },
            ) => self.stop_all(),
            Entry::Kiln(_) => {}
            Entry::Hook(h) => self.hook(h, rec.ts),
        }
    }

    fn stop_all(&mut self) {
        self.open.clear();
        self.permission = None;
        self.idle = true;
    }

    fn hook(&mut self, h: &HookEvent, ts: OffsetDateTime) {
        let agent = h.subagent.then(|| {
            h.raw
                .get("agent_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        });
        if !h.subagent
            && let Some(path) = h.raw.get("transcript_path").and_then(Value::as_str)
            && !path.is_empty()
            && self.transcript.path.as_os_str() != path
        {
            self.transcript = Transcript {
                path: path.into(),
                ..Transcript::default()
            };
        }
        if let HookKind::Notification { .. } = h.kind {
            if h.raw.get("notification_type").and_then(Value::as_str) == Some("idle_prompt") {
                self.stop_all();
            }
            return;
        }
        if self.permission.as_ref().is_some_and(|(a, _)| *a == agent) {
            self.permission = None;
        }
        match &h.kind {
            HookKind::UserPrompt { text } if !h.subagent => {
                self.open.clear();
                self.permission = None;
                self.finished = None;
                self.idle = false;
                let text = text.trim();
                if !text.is_empty() && !is_own_prompt(text) {
                    self.asked = Some(cut_words(text, ASKED_CHARS));
                    self.asked_at = Some(ts);
                }
            }
            HookKind::PreTool { tool, input } => {
                if !h.subagent {
                    self.finished = None;
                    self.idle = false;
                }
                let label = input
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                    .map_or_else(|| tool_label(tool, input), str::to_owned);
                self.open.push(Call {
                    key: call_key(h, tool, input),
                    agent,
                    label,
                });
                if self.open.len() > MAX_OPEN {
                    self.open.remove(0);
                }
            }
            HookKind::PostTool { tool, input, .. } => {
                self.end_call(&call_key(h, tool, input));
                if !h.subagent {
                    self.plan_change(tool, input, h.raw.get("tool_response"));
                }
            }
            HookKind::ToolFailed {
                tool,
                input,
                interrupted,
                ..
            } => {
                if *interrupted && !h.subagent {
                    self.stop_all();
                } else {
                    self.end_call(&call_key(h, tool, input));
                }
            }
            HookKind::PermissionAsk { tool, input } => {
                let permission = Permission {
                    tool: tool.clone(),
                    text: whole_target(input),
                    subagent: h.subagent,
                };
                self.permission = Some((agent, permission));
            }
            HookKind::Stop if !h.subagent => {
                self.open.clear();
                self.idle = true;
                self.finished = h
                    .raw
                    .get("last_assistant_message")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
            }
            HookKind::SubagentStop => self.open.retain(|c| c.agent != agent),
            HookKind::SessionStart { source } => match source.as_deref() {
                Some("compact") => {}
                Some("clear" | "resume") => {
                    *self = Self {
                        resumed_from: self.resumed_from.take(),
                        transcript: std::mem::take(&mut self.transcript),
                        idle: true,
                        ..Self::default()
                    };
                }
                _ => self.stop_all(),
            },
            HookKind::SessionEnd { reason }
                if !matches!(reason.as_deref(), Some("clear" | "resume")) =>
            {
                self.stop_all();
            }
            _ => {}
        }
    }

    fn end_call(&mut self, key: &str) {
        if let Some(at) = self.open.iter().position(|c| c.key == key) {
            self.open.remove(at);
        }
    }

    fn plan_change(&mut self, tool: &str, input: &Value, response: Option<&Value>) {
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
        match tool {
            "TodoWrite" => {
                let Some(todos) = input.get("todos").and_then(Value::as_array) else {
                    return;
                };
                self.plan = todos
                    .iter()
                    .filter_map(|t| {
                        Some(Planned {
                            id: String::new(),
                            item: PlanItem {
                                text: text(t, "content")?,
                                state: PlanState::parse(t.get("status")?.as_str()?)?,
                            },
                        })
                    })
                    .collect();
            }
            "TaskCreate" => {
                let id = response
                    .and_then(|r| r.get("task"))
                    .and_then(|t| text(t, "id"));
                let (Some(id), Some(subject)) = (id, text(input, "subject")) else {
                    return;
                };
                self.plan.retain(|p| p.id != id);
                self.plan.push(Planned {
                    id,
                    item: PlanItem {
                        text: subject,
                        state: PlanState::Pending,
                    },
                });
            }
            "TaskUpdate" => {
                let Some(id) = text(input, "taskId") else {
                    return;
                };
                if response.and_then(|r| r.get("success")) == Some(&Value::Bool(false)) {
                    return;
                }
                let status = text(input, "status");
                if status.as_deref() == Some("deleted") {
                    self.plan.retain(|p| p.id != id);
                } else if let Some(p) = self.plan.iter_mut().find(|p| p.id == id) {
                    if let Some(state) = status.as_deref().and_then(PlanState::parse) {
                        p.item.state = state;
                    }
                    if let Some(subject) = text(input, "subject") {
                        p.item.text = subject;
                    }
                }
            }
            _ => {}
        }
    }

    /// Reads the whole lines appended to the transcript; the first time, only its last
    /// [`TRANSCRIPT_TAIL`] bytes. A missing file is not an error.
    pub(crate) fn read_transcript(&mut self) {
        let t = &mut self.transcript;
        if t.path.as_os_str().is_empty() {
            return;
        }
        let Ok(meta) = fs::metadata(&t.path) else {
            return;
        };
        if !meta.is_file() {
            return;
        }
        let len = meta.len();
        if t.offset.is_some_and(|o| len < o) {
            t.offset = None;
            t.texts.clear();
        }
        let first = t.offset.is_none();
        let from = t
            .offset
            .unwrap_or_else(|| len.saturating_sub(TRANSCRIPT_TAIL));
        if len <= from {
            return;
        }
        let mut bytes = Vec::new();
        let read = fs::File::open(&t.path).and_then(|mut file| {
            file.seek(SeekFrom::Start(from))?;
            file.take(len - from).read_to_end(&mut bytes)
        });
        if read.is_err() {
            return;
        }
        let Some(end) = bytes.iter().rposition(|b| *b == b'\n').map(|i| i + 1) else {
            return;
        };
        let mut body = &bytes[..end];
        if first && from > 0 {
            let cut = body.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
            body = &body[cut..];
        }
        for line in body.split(|b| *b == b'\n') {
            read_line(line, &mut t.texts);
        }
        t.offset = Some(from + end as u64);
    }

    pub(crate) fn live(&self) -> Live {
        let why = match self.asked_at {
            Some(asked) if self.finished.is_none() => self
                .transcript
                .texts
                .iter()
                .filter(|(at, _)| at.is_none_or(|at| at >= asked))
                .map(|(_, text)| text.clone())
                .collect(),
            _ => Vec::new(),
        };
        let text = self
            .open
            .iter()
            .rev()
            .find(|c| c.agent.is_none())
            .map(|c| c.label.clone());
        let subagent_calls = self.open.iter().filter(|c| c.agent.is_some()).count();
        let doing =
            (self.finished.is_none() && (text.is_some() || subagent_calls > 0)).then_some(Doing {
                text,
                subagent_calls,
            });
        Live {
            asked: self.asked.clone(),
            why,
            doing,
            plan: self.plan.iter().map(|p| p.item.clone()).collect(),
            permission: self.permission.as_ref().map(|(_, p)| p.clone()),
            finished: self.finished.clone(),
            idle: self.idle,
            resumed_from: self.resumed_from.clone(),
        }
    }
}

/// Takes the text blocks of a main-agent assistant line; any other line is skipped.
fn read_line(line: &[u8], texts: &mut VecDeque<(Option<OffsetDateTime>, String)>) {
    let has = |needle: &[u8]| line.windows(needle.len()).any(|w| w == needle);
    if !has(b"\"assistant\"") || !has(b"\"text\"") {
        return;
    }
    let Ok(v) = serde_json::from_slice::<Value>(line.trim_ascii()) else {
        return;
    };
    let Some(message) = v.get("message") else {
        return;
    };
    let assistant = v.get("type").and_then(Value::as_str) == Some("assistant")
        || message.get("role").and_then(Value::as_str) == Some("assistant");
    if !assistant || v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let at = v
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok());
    let blocks: Vec<&str> = match message.get("content") {
        Some(Value::String(s)) => vec![s],
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect(),
        _ => return,
    };
    for text in blocks.into_iter().map(str::trim).filter(|t| !t.is_empty()) {
        texts.push_back((at, cut_words(text, WHY_CHARS)));
        if texts.len() > WHY_TEXTS {
            texts.pop_front();
        }
    }
}

fn call_key(h: &HookEvent, tool: &str, input: &Value) -> String {
    h.raw
        .get("tool_use_id")
        .and_then(Value::as_str)
        .map_or_else(|| format!("{tool}\0{input}"), str::to_owned)
}

/// A prompt Claude Code sends itself: the whole text is one `<name>...</name>` block.
pub(crate) fn is_own_prompt(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('<') else {
        return false;
    };
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    if name.is_empty() {
        return false;
    }
    let close = format!("</{name}>");
    text.find(&close)
        .is_some_and(|at| at + close.len() == text.len())
}

/// `text` in at most `max` characters, cut at a word and ended with `…`.
fn cut_words(text: &str, max: usize) -> String {
    let Some((end, _)) = text.char_indices().nth(max) else {
        return text.to_owned();
    };
    let head = &text[..end];
    let keep = head.char_indices().next_back().map_or(0, |(i, _)| i);
    let mut cut = &head[..keep];
    if !head[keep..].starts_with(char::is_whitespace)
        && let Some(space) = cut.rfind(char::is_whitespace)
        && !cut[..space].trim_end().is_empty()
    {
        cut = &cut[..space];
    }
    format!("{}…", cut.trim_end())
}

fn whole_target(input: &Value) -> String {
    [
        "command",
        "file_path",
        "notebook_path",
        "path",
        "url",
        "plan",
    ]
    .iter()
    .find_map(|k| input.get(*k).and_then(Value::as_str))
    .map_or_else(|| input.to_string(), str::to_owned)
}

/// What a Session is doing, as far as its record and log say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardState {
    /// No hook event yet.
    Starting,
    Working,
    /// A permission is asked for.
    Waiting,
    /// The turn is over.
    Idle,
    Ended,
}

impl CardState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Idle => "idle",
            Self::Ended => "ended",
        }
    }
}

/// A file the Session changed, from its git snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// Relative to the repository, with forward slashes.
    pub path: String,
    /// `None` for a binary file.
    pub added: Option<u64>,
    pub removed: Option<u64>,
    /// The other live Sessions that edited it too.
    pub others: Vec<String>,
}

/// The card of one Session. A part that is not known is `None` or empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCard {
    pub session: String,
    pub state: CardState,
    pub started: OffsetDateTime,
    pub ended: Option<OffsetDateTime>,
    /// The Ticket or External ID; `None` for a Scratch Session.
    pub ticket: Option<String>,
    pub live: Live,
    pub changed: Vec<ChangedFile>,
    /// The latest run of each kind, newest first.
    pub checks: Vec<CheckRun>,
    pub warnings: Vec<Warning>,
    /// How long the Session has been in its phase; `None` without a prompt.
    pub clock: Option<Clock>,
    /// How full the context window is, as Claude Code reports it; `None` when not reported.
    pub context_percentage: Option<u32>,
}

impl LiveCard {
    pub fn new(record: &SessionRecord, digest: &Digest, changed: Vec<ChangedFile>) -> Self {
        let mut live = digest.live.clone();
        let state = if record.state == SessionState::Ended {
            live.doing = None;
            live.permission = None;
            CardState::Ended
        } else if live.permission.is_some() {
            CardState::Waiting
        } else if record.state == SessionState::Starting {
            CardState::Starting
        } else if live.idle {
            CardState::Idle
        } else {
            CardState::Working
        };
        let mut checks: Vec<CheckRun> = Vec::new();
        for run in &digest.checks {
            if checks.iter().all(|c| c.kind != run.kind) {
                checks.push(run.clone());
            }
        }
        Self {
            session: record.id.clone(),
            state,
            started: record.started_at,
            ended: record.ended_at,
            ticket: record.binding.id().map(str::to_owned),
            live,
            changed,
            checks,
            warnings: digest.warnings.clone(),
            clock: None,
            context_percentage: None,
        }
    }
}

/// The files `record`'s Session changed. Runs git: ask for it apart from the rest of the card.
/// Empty outside git and without a start snapshot.
pub fn changed_files(
    index: &Index,
    record: &SessionRecord,
    touched: &[Touched],
) -> Result<Vec<ChangedFile>> {
    let SessionDiff::Diff(diff) = session_diff(index, record)? else {
        return Ok(Vec::new());
    };
    let paths = context_for(index, record);
    let others: HashMap<String, &Vec<String>> = touched
        .iter()
        .filter(|t| !t.others.is_empty())
        .map(|t| (file_key(&paths.normalize(&t.path)), &t.others))
        .collect();
    Ok(diff
        .files
        .into_iter()
        .map(|f| ChangedFile {
            others: others
                .get(&file_key(&f.path))
                .map(|o| (*o).clone())
                .unwrap_or_default(),
            added: f.added,
            removed: f.removed,
            path: f.path,
        })
        .collect())
}

#[derive(Debug)]
struct Seen {
    at: Instant,
    ended: bool,
    files: Vec<ChangedFile>,
}

/// The changed files of the cards that were on screen. One caller reads at a time (`&mut`).
#[derive(Debug, Default)]
pub struct ChangedCache {
    sessions: HashMap<String, Seen>,
}

impl ChangedCache {
    /// True when git should be asked again: never read, the Session has ended since, or it is
    /// running and the last read is [`CHANGED_EVERY`] old.
    pub fn is_due(&self, session: &str, ended: bool, now: Instant) -> bool {
        self.sessions.get(session).is_none_or(|r| {
            ended != r.ended || (!ended && now.duration_since(r.at) >= CHANGED_EVERY)
        })
    }

    /// The changed files of a card on screen, read again only when due. A failed read keeps the
    /// files read before.
    pub fn files(
        &mut self,
        index: &Index,
        record: &SessionRecord,
        touched: &[Touched],
        now: Instant,
    ) -> &[ChangedFile] {
        let ended = record.state == SessionState::Ended;
        if self.is_due(&record.id, ended, now) {
            let before = self.sessions.remove(&record.id).map(|r| r.files);
            let files = changed_files(index, record, touched)
                .ok()
                .or(before)
                .unwrap_or_default();
            self.sessions.insert(
                record.id.clone(),
                Seen {
                    // After the read: a slow one must not make the next due at once.
                    at: now.max(Instant::now()),
                    ended,
                    files,
                },
            );
        }
        &self.sessions[&record.id].files
    }
}

#[cfg(test)]
mod tests;
