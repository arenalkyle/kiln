//! Sessions: one agent run in one terminal, bound to a Ticket, an External ticket or nothing
//! (Scratch). A Session's record is derived from its event log (see [`crate::events`]); the
//! SQLite index keeps a rebuildable copy.

mod launch;
mod statusline;
mod typed;

use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::error::{Error, Result};
use crate::events::{Entry, HookKind, KilnEvent, Record};
use crate::settings::ExternalPrefix;

pub(crate) use launch::is_claude;
pub use launch::{
    AGENT_HOOK_EVENTS, PreparedSession, StartOptions, StartedSession, account_of,
    agent_settings_json, current_branch, default_hook_path, is_ghost, prepare_session,
    prepare_session_opts, split_command, start_session, workspace_key_of,
};

/// Time-sortable unique ID: 12 hex digits of Unix milliseconds, then 8 random hex digits.
/// Safe as a file name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

impl SessionId {
    /// At `let mut hasher = …`: `RandomState` is seeded randomly per instance; mixing in the pid
    /// and a counter keeps IDs distinct even when the OS source repeats.
    pub fn generate() -> Self {
        use std::hash::{BuildHasher, Hasher, RandomState};
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(millis);
        hasher.write_u32(std::process::id());
        hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
        let random = hasher.finish() & 0xffff_ffff;
        Self(format!("{:012x}{random:08x}", millis & 0xffff_ffff_ffff))
    }

    /// Accepts IDs made of ASCII letters, digits, `-` and `_` (what the hook accepts).
    pub fn parse(text: &str) -> Result<Self> {
        let ok = !text.is_empty()
            && text.len() <= 128
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if ok {
            Ok(Self(text.to_owned()))
        } else {
            Err(Error::Session(format!("invalid Session ID {text:?}")))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The last six characters of a Session ID: the random part, so it tells Sessions apart (the
/// start is the clock).
pub fn short_id(id: &str) -> &str {
    let from = id.len().saturating_sub(6);
    id.get(from..).unwrap_or(id)
}

/// What a Session works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding {
    /// A Ticket of the Workspace (the Ticket ID as written).
    Ticket(String),
    /// A ticket in another tracker, recognised by its ID; `url` comes from the Settings template.
    External {
        id: String,
        url: String,
    },
    Scratch,
}

impl Binding {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Ticket(_) => "ticket",
            Self::External { .. } => "external",
            Self::Scratch => "scratch",
        }
    }

    /// The Ticket or External ticket ID.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Ticket(id) | Self::External { id, .. } => Some(id),
            Self::Scratch => None,
        }
    }

    /// Tab title: the ID, or "Scratch".
    pub fn label(&self) -> String {
        self.id()
            .map_or_else(|| "Scratch".to_owned(), str::to_owned)
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Ticket(id) => json!({"kind": "ticket", "id": id}),
            Self::External { id, url } => json!({"kind": "external", "id": id, "url": url}),
            Self::Scratch => json!({"kind": "scratch"}),
        }
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        match v.get("kind")?.as_str()? {
            "ticket" => Some(Self::Ticket(text("id")?)),
            "external" => Some(Self::External {
                id: text("id")?,
                url: text("url").unwrap_or_default(),
            }),
            "scratch" => Some(Self::Scratch),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// Started by Kiln, no hook event yet.
    Starting,
    /// At least one hook event arrived.
    Running,
    /// `SessionEnd` arrived, or the terminal exited.
    Ended,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Ended => "ended",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "starting" => Some(Self::Starting),
            "running" => Some(Self::Running),
            "ended" => Some(Self::Ended),
            _ => None,
        }
    }
}

/// A Session as derived from its event log.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRecord {
    pub id: String,
    pub state: SessionState,
    pub binding: Binding,
    /// Canonical Workspace root.
    pub workspace: String,
    pub cwd: String,
    /// The agent command line Kiln ran.
    pub agent: String,
    pub branch: Option<String>,
    pub terminal: Option<u64>,
    /// Process ID of the Kiln process that started the Session.
    pub pid: Option<u32>,
    pub started_at: OffsetDateTime,
    pub last_event_at: Option<OffsetDateTime>,
    pub ended_at: Option<OffsetDateTime>,
    pub end_reason: Option<String>,
    pub exit_code: Option<u32>,
    /// The agent's current session ID (`session_id` in main-agent hook payloads).
    pub agent_session: Option<String>,
    /// Hook events, sub-agent ones included.
    pub events: u64,
    pub subagent_events: u64,
    pub prompts: u64,
    /// `PreToolUse` events from the main agent.
    pub tools: u64,
    /// Log lines that were not valid events.
    pub skipped_lines: u64,
    /// The further Claude account it runs in; `None` for the first.
    pub account: Option<String>,
}

/// Finds External ticket IDs in text using the Settings prefixes.
#[derive(Debug, Clone, Default)]
pub struct Detector {
    prefixes: Vec<ExternalPrefix>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Detector {
    pub fn new(prefixes: &[ExternalPrefix]) -> Self {
        Self {
            prefixes: prefixes
                .iter()
                .filter(|p| !p.prefix.is_empty())
                .cloned()
                .collect(),
        }
    }

    /// The earliest `\b(PREFIX)-\d+\b` match (case-insensitive) in `text`. The ID is normalised
    /// to the prefix as written in Settings.
    pub fn detect(&self, text: &str) -> Option<Binding> {
        self.detect_all(text).into_iter().next()
    }

    /// Every External ticket ID in `text` (word-bounded, case-insensitive), in order.
    pub fn detect_all(&self, text: &str) -> Vec<Binding> {
        let mut found = Vec::new();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        for start in 0..chars.len() {
            if start > 0 && is_word(chars[start - 1].1) {
                continue;
            }
            for p in &self.prefixes {
                if let Some(digits) = match_at(&chars, start, &p.prefix) {
                    let id = format!("{}-{digits}", p.prefix);
                    let url = p.url_template.replace("{id}", &id);
                    found.push(Binding::External { id, url });
                    break;
                }
            }
        }
        found
    }
}

/// The digits of `prefix-<digits>` at `start`, with a word boundary after them.
fn match_at(chars: &[(usize, char)], start: usize, prefix: &str) -> Option<String> {
    let mut i = start;
    for expected in prefix.chars() {
        let (_, c) = chars.get(i)?;
        if !c.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
        i += 1;
    }
    if chars.get(i)?.1 != '-' {
        return None;
    }
    i += 1;
    let first = i;
    while chars.get(i).is_some_and(|(_, c)| c.is_ascii_digit()) {
        i += 1;
    }
    if i == first || chars.get(i).is_some_and(|(_, c)| is_word(*c)) {
        return None;
    }
    Some(chars[first..i].iter().map(|(_, c)| *c).collect())
}

impl SessionRecord {
    /// Starts a record from the `session_started` line; `None` for any other record.
    pub fn from_started(rec: &Record) -> Option<Self> {
        let Entry::Kiln(KilnEvent::SessionStarted {
            binding,
            workspace,
            cwd,
            agent,
            branch,
            pid,
            ..
        }) = &rec.entry
        else {
            return None;
        };
        Some(Self {
            id: rec.session.clone(),
            state: SessionState::Starting,
            binding: binding.clone(),
            workspace: workspace.clone(),
            cwd: cwd.clone(),
            agent: agent.clone(),
            branch: branch.clone(),
            terminal: None,
            pid: *pid,
            started_at: rec.ts,
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
            account: None,
        })
    }

    fn end(&mut self, ts: OffsetDateTime, reason: String) {
        if self.state != SessionState::Ended {
            self.state = SessionState::Ended;
            self.ended_at = Some(ts);
            self.end_reason = Some(reason);
        }
    }

    /// Folds one record into the Session. Lifecycle: Starting, Running at the first hook
    /// event, Ended at `SessionEnd` (not of `/clear` or `/resume`), a failed start or the terminal's exit (whichever comes
    /// first; the exit code is still recorded when it arrives later). A Scratch Session binds
    /// to an External ticket found in its first prompt, else in the branch name.
    ///
    /// At `if let Some(id) = …`: The current conversation: `/clear` and `/resume` change it.
    ///
    /// At `HookKind::SessionEnd { reason }`: `/clear` and `/resume` end a conversation, not the
    /// Session.
    pub fn apply(&mut self, rec: &Record, detector: &Detector) {
        match &rec.entry {
            Entry::Kiln(
                KilnEvent::SessionStarted { .. }
                | KilnEvent::SessionGhost
                | KilnEvent::GhostStage
                | KilnEvent::SnapshotTaken { .. }
                | KilnEvent::SnapshotFailed { .. }
                | KilnEvent::WorktreeListed { .. },
            ) => {}
            Entry::Kiln(KilnEvent::SessionAccount { account }) => {
                self.account = Some(account.clone());
            }
            Entry::Kiln(KilnEvent::SessionRebound { binding }) => self.binding = binding.clone(),
            Entry::Kiln(KilnEvent::SessionEnded { reason }) => self.end(rec.ts, reason.clone()),
            Entry::Kiln(KilnEvent::TerminalAttached { terminal }) => {
                self.terminal = Some(*terminal)
            }
            Entry::Kiln(KilnEvent::TerminalExited { code }) => {
                self.exit_code = *code;
                self.end(rec.ts, "terminal exited".into());
            }
            Entry::Kiln(KilnEvent::TerminalClosed) => {
                self.end(rec.ts, "terminal closed".into());
            }
            Entry::Kiln(KilnEvent::StartFailed { error }) => {
                self.end(rec.ts, format!("start failed: {error}"));
            }
            Entry::Hook(hook) => {
                if self.state == SessionState::Starting {
                    self.state = SessionState::Running;
                }
                self.events += 1;
                self.last_event_at = Some(rec.ts);
                if hook.subagent {
                    self.subagent_events += 1;
                    return;
                }
                if let Some(id) = hook.raw.get("session_id").and_then(Value::as_str) {
                    self.agent_session = Some(id.to_owned());
                }
                match &hook.kind {
                    HookKind::UserPrompt { text } => {
                        if self.prompts == 0 && self.binding == Binding::Scratch {
                            let own = text
                                .split_once(crate::fresh::CONTINUES)
                                .map_or(text.as_str(), |(before, _)| before);
                            let found = detector.detect(own).or_else(|| {
                                self.branch.as_deref().and_then(|b| detector.detect(b))
                            });
                            if let Some(b) = found {
                                self.binding = b;
                            }
                        }
                        self.prompts += 1;
                    }
                    HookKind::PreTool { .. } => self.tools += 1,
                    HookKind::SessionEnd { reason }
                        if !matches!(reason.as_deref(), Some("clear" | "resume")) =>
                    {
                        let reason = reason.clone().unwrap_or_else(|| "session end".into());
                        self.end(rec.ts, reason);
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
