//! What a Session needs from the user right now (8.2 Ticker): is the agent waiting on a
//! permission prompt or for input, how many tool calls hit a permission prompt, and what the
//! agent did last. Derived from the main agent's hook events in the Session's event log; sub-agent
//! events never count. Pure: nothing here is stored, and an [`AttentionTracker`] keeps a byte
//! offset into the append-only log so a refresh only parses the new lines.
//!
//! Rules (best effort; Claude Code's payloads are not a contract):
//! - A `Notification` whose `notification_type` is `permission_prompt` (or, without a type, whose
//!   `message` mentions permission or approval) puts the Session in [`WaitKind::Permission`]; type
//!   `idle_prompt` or `elicitation_dialog` (or a message that says it is waiting for input) puts
//!   it in [`WaitKind::Input`]. Other notifications change nothing.
//! - Any later main-agent `PreToolUse`, `PostToolUse`, `UserPromptSubmit`, `Stop`, `SessionStart`
//!   or `SessionEnd` clears the wait. The `SessionStart` of an auto-compact (source `compact`)
//!   happens mid-turn and changes nothing.
//! - The turn is over after `Stop`, `SessionStart`, `SessionEnd`, an interrupted tool call, or an
//!   `idle_prompt` with no permission or question open (an interrupt with no tool call sends no
//!   other hook). `idle_since` keeps the first of these while idle.
//! - `open_tools` counts main-agent tool calls without a `PostToolUse`; `Stop`, `UserPromptSubmit`,
//!   `SessionStart`/`SessionEnd` and an `idle_prompt` notification forget them (a denied, failed or
//!   interrupted call reports no `PostToolUse`, so only those end its wait).
//! - A permission `Notification` while a `PreToolUse` has no `PostToolUse` yet counts that tool
//!   call as blocked (once). A `PostToolUse` whose response says the user rejected the call
//!   counts too, when the call was not counted already.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde_json::Value;
use time::{Duration, OffsetDateTime};

use crate::dirs::Dirs;
use crate::error::Result;
use crate::events::{Entry, HookKind, KilnEvent, Record, read_from};
use crate::session::{SessionRecord, SessionState};

/// Longest message kept for a wait, in characters.
pub const MESSAGE_CHARS: usize = 80;
/// Longest tool target (file name, command) in a "last tool" label, in characters.
pub const TARGET_CHARS: usize = 32;
/// Pre-tool calls waiting for their `PostToolUse`; older ones are forgotten.
const MAX_PENDING: usize = 64;
/// Sessions that ended longer ago than this are not tracked.
pub const RECENT_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitKind {
    /// A tool call needs the user's permission.
    Permission,
    /// The agent waits for the user's input (idle, or a question).
    Input,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub kind: WaitKind,
    /// The notification text on one line, cut to [`MESSAGE_CHARS`].
    pub message: String,
    pub since: OffsetDateTime,
}

/// What the log says about one Session right now.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionAttention {
    pub waiting: Option<Waiting>,
    /// Tool calls that hit a permission prompt (see the module docs).
    pub blocked_calls: u32,
    /// The agent's last tool, e.g. `Edit b.txt`.
    pub last_tool: Option<String>,
    /// The main agent finished its turn (or has not started one): nothing is running.
    pub idle: bool,
    /// A resumed conversation that has had no prompt from the user yet. Claude Code may be
    /// asking how to resume it, so nothing is written to it.
    pub resumed_unprompted: bool,
    /// `/clear` emptied the conversation and nothing has been sent to it since.
    pub cleared: bool,
    /// Main-agent tool calls with a `PreToolUse` and no `PostToolUse` or clearing event yet. While
    /// there are any, a permission prompt may be on screen before its `Notification` arrives.
    pub open_tools: usize,
    /// Spans (call start, call end) of tool calls during which a permission prompt or question was
    /// shown, newest last (at most 16). Short keys typed in one answer it (see
    /// `review::deliver::has_draft`).
    pub answer_windows: Vec<(OffsetDateTime, OffsetDateTime)>,
    /// When the last `UserPromptSubmit` arrived: what the user last sent to the agent.
    pub last_prompt: Option<OffsetDateTime>,
    /// The agent's transcript file, as the hook payloads name it.
    pub transcript: Option<String>,
    pub last_event: Option<OffsetDateTime>,
    /// When the agent or the user last did something: every event except the reminder that the
    /// agent has been waiting (`idle_prompt`).
    pub last_activity: Option<OffsetDateTime>,
    /// When the main agent's turn ended (see the module docs), while it is idle.
    pub idle_since: Option<OffsetDateTime>,
    /// When the last wait (permission or question) ended, by a call, a prompt, or the turn ending.
    pub wait_ended: Option<OffsetDateTime>,
}

impl Default for SessionAttention {
    fn default() -> Self {
        Self {
            waiting: None,
            blocked_calls: 0,
            last_tool: None,
            idle: true,
            resumed_unprompted: false,
            cleared: false,
            open_tools: 0,
            last_prompt: None,
            answer_windows: Vec::new(),
            transcript: None,
            last_event: None,
            last_activity: None,
            idle_since: None,
            wait_ended: None,
        }
    }
}

fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

/// How a notification reads: a permission prompt, a wait for input, or neither.
pub fn wait_kind(message: Option<&str>, notification_type: Option<&str>) -> Option<WaitKind> {
    match notification_type.map(str::trim).filter(|t| !t.is_empty()) {
        Some("permission_prompt") => return Some(WaitKind::Permission),
        Some("idle_prompt" | "elicitation_dialog") => return Some(WaitKind::Input),
        Some(_) => return None,
        None => {}
    }
    let text = message?.to_lowercase();
    if text.contains("permission") || text.contains("approval") || text.contains("approve") {
        Some(WaitKind::Permission)
    } else if text.contains("waiting for your input") || text.contains("waiting for input") {
        Some(WaitKind::Input)
    } else {
        None
    }
}

/// True when a tool response summary says the user turned the call down.
fn was_rejected(response: Option<&str>) -> bool {
    let text = response.unwrap_or_default().to_lowercase();
    text.contains("doesn't want to proceed")
        || text.contains("does not want to proceed")
        || text.contains("tool use was rejected")
        || text.contains("permission to use") && text.contains("has been denied")
}

/// `Edit b.txt`, `Bash cargo test`: the tool and the most telling part of its input.
pub fn tool_label(tool: &str, input: &Value) -> String {
    let base = |p: &str| p.rsplit(['/', '\\']).next().unwrap_or(p).to_owned();
    let target = ["file_path", "path", "notebook_path"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .map(base)
        .or_else(|| {
            ["command", "pattern", "url", "description"]
                .iter()
                .find_map(|k| input.get(*k).and_then(Value::as_str))
                .map(str::to_owned)
        })
        .map(|t| one_line(&t, TARGET_CHARS))
        .unwrap_or_default();
    format!("{tool} {target}").trim().to_owned()
}

fn call_key(tool: &str, input: &Value) -> String {
    format!("{tool}\u{0}{input}")
}

/// A main-agent tool call without a result yet.
#[derive(Debug, Clone)]
struct Pending {
    key: String,
    /// Counted as blocked by a permission prompt.
    counted: bool,
    /// A permission prompt or question came up while it was open.
    gated: bool,
    pre: OffsetDateTime,
}

/// Longest list of answer windows kept.
const MAX_WINDOWS: usize = 16;

/// Folds a Session's events into a [`SessionAttention`].
#[derive(Debug, Clone, Default)]
pub struct AttentionTracker {
    offset: u64,
    state: SessionAttention,
    /// Tool calls without a `PostToolUse` yet, oldest first, with whether they were counted.
    pending: Vec<Pending>,
}

impl AttentionTracker {
    pub fn state(&self) -> &SessionAttention {
        &self.state
    }

    /// Byte offset in the log up to which lines were consumed.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Parses the lines appended to `log` since the last refresh. A log that got shorter starts
    /// over. Returns how many events were consumed.
    pub fn refresh(&mut self, log: &Path) -> Result<usize> {
        let len = fs::metadata(log).map_or(0, |m| m.len());
        if len < self.offset {
            *self = Self::default();
        }
        if len == self.offset {
            return Ok(0);
        }
        let tail = read_from(log, self.offset)?;
        for rec in &tail.records {
            self.push(rec);
        }
        self.offset = tail.next_offset;
        Ok(tail.records.len())
    }

    fn close_window(&mut self, from: OffsetDateTime, to: OffsetDateTime) {
        let w = &mut self.state.answer_windows;
        w.push((from, to));
        if w.len() > MAX_WINDOWS {
            w.remove(0);
        }
    }

    /// Forgets the open calls at `at`; the ones that had a prompt or question end their window.
    fn forget_pending(&mut self, at: OffsetDateTime) {
        for p in std::mem::take(&mut self.pending) {
            if p.gated {
                self.close_window(p.pre, at);
            }
        }
    }

    /// Clears an open wait at `at`, remembering when it ended.
    fn end_wait(&mut self, at: OffsetDateTime) {
        if self.state.waiting.take().is_some() {
            self.state.wait_ended = Some(at);
        }
    }

    /// The main agent's turn is over. While it stays over, the first time is kept.
    fn end_turn(&mut self, at: OffsetDateTime) {
        if !self.state.idle || self.state.idle_since.is_none() {
            self.state.idle_since = Some(at);
        }
        self.state.idle = true;
    }

    fn end_call(&mut self, tool: &str, input: &Value, response: Option<&str>, at: OffsetDateTime) {
        self.end_wait(at);
        self.state.idle = false;
        let key = call_key(tool, input);
        let done = self
            .pending
            .iter()
            .rposition(|p| p.key == key)
            .map(|i| self.pending.remove(i));
        if let Some(p) = done.as_ref().filter(|p| p.gated) {
            self.close_window(p.pre, at);
        }
        let counted = done.map(|p| p.counted);
        if counted != Some(true) && was_rejected(response) {
            self.state.blocked_calls += 1;
        }
    }

    /// Takes one event of the log.
    ///
    /// At `self.forget_pending(rec.ts);`: The turn is over, whatever tool calls never reported
    /// back.
    pub fn push(&mut self, rec: &Record) {
        if let Entry::Kiln(KilnEvent::SessionStarted {
            resumed_from: Some(_),
            ..
        }) = &rec.entry
        {
            self.state.resumed_unprompted = true;
        }
        let Entry::Hook(h) = &rec.entry else { return };
        if h.subagent || matches!(h.kind, HookKind::PermissionAsk { .. }) {
            return;
        }
        self.state.last_event = Some(rec.ts);
        if h.raw.get("notification_type").and_then(Value::as_str) != Some("idle_prompt") {
            self.state.last_activity = Some(rec.ts);
        }
        if let Some(t) = h.raw.get("transcript_path").and_then(Value::as_str)
            && !t.is_empty()
        {
            self.state.transcript = Some(t.to_owned());
        }
        match &h.kind {
            HookKind::SessionStart { source } if source.as_deref() != Some("compact") => {
                self.state.cleared = source.as_deref() == Some("clear");
            }
            HookKind::UserPrompt { .. } | HookKind::PreTool { .. } => self.state.cleared = false,
            _ => {}
        }
        match &h.kind {
            HookKind::PreTool { tool, input } => {
                self.end_wait(rec.ts);
                self.state.idle = false;
                self.state.last_tool = Some(tool_label(tool, input));
                self.pending.push(Pending {
                    key: call_key(tool, input),
                    counted: false,
                    gated: false,
                    pre: rec.ts,
                });
                if self.pending.len() > MAX_PENDING {
                    self.pending.remove(0);
                }
            }
            HookKind::PostTool {
                tool,
                input,
                response,
            } => self.end_call(tool, input, response.as_deref(), rec.ts),
            HookKind::ToolFailed {
                tool,
                input,
                error,
                interrupted,
            } => {
                self.end_call(tool, input, Some(error), rec.ts);
                if *interrupted {
                    self.end_turn(rec.ts);
                    self.forget_pending(rec.ts);
                }
            }
            HookKind::UserPrompt { .. } => {
                self.state.last_prompt = Some(rec.ts);
                self.state.resumed_unprompted = false;
                self.end_wait(rec.ts);
                self.state.idle = false;
                self.forget_pending(rec.ts);
            }
            HookKind::SessionStart { source } if source.as_deref() == Some("compact") => {}
            HookKind::Stop | HookKind::SessionStart { .. } | HookKind::SessionEnd { .. } => {
                self.end_wait(rec.ts);
                self.end_turn(rec.ts);
                self.forget_pending(rec.ts);
            }
            HookKind::Notification { message } => {
                let ty = h.raw.get("notification_type").and_then(Value::as_str);
                if ty == Some("idle_prompt") {
                    self.forget_pending(rec.ts);
                    self.state.open_tools = 0;
                    if self.state.waiting.is_some() {
                        return;
                    }
                    self.end_turn(rec.ts);
                }
                let Some(kind) = wait_kind(message.as_deref(), ty) else {
                    return;
                };
                self.state.waiting = Some(Waiting {
                    kind,
                    message: one_line(message.as_deref().unwrap_or_default(), MESSAGE_CHARS),
                    since: rec.ts,
                });
                if kind == WaitKind::Permission
                    && let Some(call) = self.pending.iter_mut().rev().find(|p| !p.counted)
                {
                    call.counted = true;
                    self.state.blocked_calls += 1;
                }
                if ty != Some("idle_prompt")
                    && let Some(call) = self.pending.iter_mut().rev().find(|p| !p.gated)
                {
                    call.gated = true;
                }
            }
            HookKind::SubagentStop | HookKind::PermissionAsk { .. } | HookKind::Unknown { .. } => {}
        }
        self.state.open_tools = self.pending.len();
    }
}

/// True for Sessions worth tracking at `now`: not ended, or ended within [`RECENT_DAYS`].
pub fn is_recent(s: &SessionRecord, now: OffsetDateTime) -> bool {
    if s.state != SessionState::Ended {
        return true;
    }
    let last = s.ended_at.or(s.last_event_at).unwrap_or(s.started_at);
    now - last <= Duration::days(RECENT_DAYS)
}

/// The trackers of every recent Session of a Workspace, kept between refreshes.
#[derive(Debug, Default)]
pub struct AttentionCache {
    sessions: HashMap<String, AttentionTracker>,
}

impl AttentionCache {
    /// Brings the tracker of each recent Session up to date and forgets the others.
    pub fn refresh(&mut self, dirs: &Dirs, sessions: &[SessionRecord], now: OffsetDateTime) {
        self.sessions
            .retain(|id, _| sessions.iter().any(|s| s.id == *id && is_recent(s, now)));
        for s in sessions.iter().filter(|s| is_recent(s, now)) {
            let log = dirs.events_dir().join(format!("{}.jsonl", s.id));
            let t = self.sessions.entry(s.id.clone()).or_default();
            let _ = t.refresh(&log);
        }
    }

    pub fn get(&self, session: &str) -> Option<&SessionAttention> {
        self.sessions.get(session).map(AttentionTracker::state)
    }

    /// Every tracked Session's state.
    pub fn states(&self) -> HashMap<String, SessionAttention> {
        self.sessions
            .iter()
            .map(|(id, t)| (id.clone(), t.state().clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests;
