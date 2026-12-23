//! Accepted findings (9.2) and answers to agent Decision cards (ADR-0014) reach the working
//! agent. Accepting a finding card, or answering a question, queues a delivery
//! (`deliveries.jsonl`, `docs/FORMATS.md`, "Deliveries"); [`Pump::run`] sends the pending ones to
//! the terminal of the Session that did the work, but only when that is safe:
//!
//! - Finding text comes from a model that read repo content, so it is untrusted. [`clean`] strips
//!   escape sequences and control characters (so no bracketed-paste end marker survives), invisible
//!   and bidi characters, and caps the length. The text is written as one bracketed paste when the
//!   terminal enabled that mode, else flattened to one line, then Enter submits it.
//! - [`decide`] never types into the wrong place: an ended Session, a closed terminal, a terminal
//!   that is not the Session's agent (a plain shell) and a Session in another Kiln process are
//!   "blocked"; an agent that has not started, is mid-turn, just reported in, or just got text is
//!   "waiting"; an agent at a permission prompt or asking a question is never sent anything (the
//!   paste plus Enter could answer it). Pending deliveries stay visible with the reason.
//! - A tool call that has not reported back may be waiting at a permission prompt whose
//!   notification is late, so it is never written to either (not even by "Send now"). Text the
//!   user typed into the terminal since the agent's last prompt (see [`has_draft`]) may be a draft or an open menu:
//!   delivery waits, and "Send after my text" overrides.
//! - All pending findings of one Session go out as one paste, so text never interleaves, and a
//!   delivery is sent once (recorded by card ID).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::cards::is_finding;
use crate::attention::{SessionAttention, WaitKind};
use crate::cards::{ANSWER_TEXT_CHARS, Card, DECISION_META, DECLINE, OTHER};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{append_line, format_ts};
use crate::session::{Binding, SessionRecord, SessionState};
use crate::terminal::{AgentPhase, TermMode, TerminalId, TerminalService, TextInput};

pub const DELIVERIES_VERSION: u64 = 1;

/// Longest text of one finding, in characters.
pub const FINDING_CHARS: usize = 1500;
/// Longest text of one paste (findings that do not fit wait for the next one).
pub const BATCH_CHARS: usize = 6000;
/// An agent whose last event is younger than this is not written to yet (hook events lag).
pub const SETTLE: Duration = Duration::seconds(1);
/// After a paste, wait this long for the agent's next event before sending more.
pub const SENT_GUARD: Duration = Duration::seconds(10);

// ---------------------------------------------------------------------------------- sanitizing

/// `text` without escape sequences: CSI (`ESC [ ... final`), string sequences (OSC, DCS, APC, PM,
/// SOS up to BEL or `ESC \`) and two-character escapes.
pub fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            Some('[') => {
                it.next();
                for n in it.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&n) {
                        break;
                    }
                }
            }
            Some(']' | 'P' | 'X' | '^' | '_') => {
                it.next();
                while let Some(n) = it.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' {
                        if it.peek() == Some(&'\\') {
                            it.next();
                        }
                        break;
                    }
                }
            }
            Some(_) => {
                it.next();
            }
            None => {}
        }
    }
    out
}

fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// `text` cut to `max` characters, with an ellipsis when cut.
pub fn cap(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// Untrusted text made safe for a pty: escape sequences, control characters (tab becomes a space,
/// newlines stay) and invisible or bidi characters removed, runs of blank lines collapsed, cut to
/// `max` characters.
pub fn clean(text: &str, max: usize) -> String {
    let text = strip_escapes(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut out = String::with_capacity(text.len().min(max * 4));
    let mut newlines = 0;
    for c in text.chars() {
        let c = match c {
            '\t' => ' ',
            c if c != '\n' && (c.is_control() || is_invisible(c)) => continue,
            c => c,
        };
        if c == '\n' {
            newlines += 1;
            if newlines > 2 {
                continue;
            }
        } else {
            newlines = 0;
        }
        out.push(c);
    }
    cap(out.trim(), max)
}

fn meta_text(meta: &Value, key: &str, max: usize) -> String {
    meta.get(key)
        .and_then(Value::as_str)
        .map(|v| clean(v, max))
        .unwrap_or_default()
}

/// What a delivery is listed as: a finding by its own title (the card's asks a question about
/// the file), an answer by the question.
fn delivery_title(card: &Card) -> String {
    let title = if is_finding(card) {
        format!(
            "[{}] {}",
            meta_text(&card.meta, "severity", 12),
            meta_text(&card.meta, "title", 160)
        )
    } else {
        clean(&card.title, 200)
    };
    cap(&title.replace('\n', " "), 160)
}

/// The text one finding contributes to a paste, from a finding card's `meta`.
pub fn finding_text(meta: &Value) -> String {
    let severity = meta_text(meta, "severity", 12);
    let file = meta_text(meta, "file", 200);
    let place = match meta.get("line").and_then(Value::as_u64) {
        Some(l) => format!("{file}:{l}"),
        None => file,
    };
    let mut text = format!(
        "[{severity}] {place} - {}",
        meta_text(meta, "title", 160).replace('\n', " ")
    );
    let detail = meta_text(meta, "detail", 900);
    if !detail.is_empty() {
        text.push('\n');
        text.push_str(&detail);
    }
    let suggestion = meta_text(meta, "suggestion", 400);
    if !suggestion.is_empty() {
        text.push_str("\nSuggestion: ");
        text.push_str(&suggestion);
    }
    cap(&text, FINDING_CHARS)
}

/// The message an answered agent Decision card sends; the card must carry its resolution.
pub fn answer_text(card: &Card) -> Option<String> {
    let r = card.resolved.as_ref()?;
    let line = |t: &str, max| clean(t, max).replace('\n', " ");
    let note = r
        .text
        .as_deref()
        .map(|t| clean(t, ANSWER_TEXT_CHARS))
        .unwrap_or_default();
    let question = line(&card.title, 200);
    let mut out = format!("Answer to your question \"{question}\": ");
    match r.option_key.as_str() {
        OTHER => {
            out.push_str("none of the options: ");
            out.push_str(&note);
            return Some(out);
        }
        DECLINE => out.push_str("declined; do not do any of the options"),
        key => {
            let o = card.options.iter().find(|o| o.key == key)?;
            out.push_str(&line(&o.label, 100));
            out.push('.');
            if let Some(effect) = &o.effect {
                out.push(' ');
                out.push_str(&line(effect, 300));
            }
        }
    }
    if !note.is_empty() {
        if !out.ends_with(['.', '!', '?']) {
            out.push('.');
        }
        out.push_str(" Note: ");
        out.push_str(&note);
    }
    Some(out)
}

/// One paste: the `answers` first, then the `findings` (numbered) under their own heading.
/// Always clean when the texts are.
pub fn compose(answers: &[&str], findings: &[&str]) -> String {
    let mut out = answers.join("\n\n");
    if findings.is_empty() {
        return out;
    }
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    let head = if findings.len() == 1 {
        "Code review finding for your changes. Check it against the code, fix it if it is valid, and tell me if you disagree."
    } else {
        "Code review findings for your changes. Check each against the code, fix the ones that are valid, and tell me about any you disagree with."
    };
    out.push_str(head);
    for (n, t) in findings.iter().enumerate() {
        out.push_str("\n\n");
        if findings.len() > 1 {
            out.push_str(&format!("{}. ", n + 1));
        }
        out.push_str(t);
    }
    out
}

/// The bytes to write to a terminal: `text` as one bracketed paste when `bracketed`, else flattened
/// to one line, then Enter. Control characters are dropped again here, as a last line of defence.
pub fn encode(text: &str, bracketed: bool) -> Vec<u8> {
    let safe: String = text
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let mut out = Vec::with_capacity(safe.len() + 16);
    if bracketed {
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(safe.replace('\n', "\r").as_bytes());
        out.extend_from_slice(b"\x1b[201~");
    } else {
        out.extend_from_slice(
            safe.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .as_bytes(),
        );
    }
    out.push(b'\r');
    out
}

// -------------------------------------------------------------------------------------- store

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryStatus {
    Pending,
    Delivered {
        at: OffsetDateTime,
        terminal: Option<u64>,
    },
    Cancelled {
        at: OffsetDateTime,
    },
}

/// An accepted finding, or the answer to an agent's question, on its way to the agent. `id` is
/// the card's ID.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub id: String,
    pub queued: OffsetDateTime,
    pub workspace: String,
    /// The Session that did the work; `None` for a Ticket-wide review (the Ticket's latest live
    /// Session is used then).
    pub session: Option<String>,
    pub ticket: Option<String>,
    /// The card's title, for display.
    pub title: String,
    /// Clean text of the finding (see [`finding_text`]) or the answer (see [`answer_text`]).
    pub text: String,
    /// The answer to a Decision card, not a finding.
    pub answer: bool,
    pub status: DeliveryStatus,
}

impl Delivery {
    pub fn is_pending(&self) -> bool {
        self.status == DeliveryStatus::Pending
    }
}

fn parse_ts(text: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(text, &Rfc3339).ok()
}

/// The deliveries file.
#[derive(Debug, Clone)]
pub struct DeliveryStore {
    path: PathBuf,
}

impl DeliveryStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn for_dirs(dirs: &Dirs) -> Self {
        Self::new(dirs.deliveries_file())
    }

    fn line(ty: &str, ts: OffsetDateTime, fields: Value) -> String {
        let mut obj = json!({"v": DELIVERIES_VERSION, "ts": format_ts(ts), "type": ty});
        if let (Some(o), Some(extra)) = (obj.as_object_mut(), fields.as_object()) {
            o.extend(extra.clone());
        }
        format!("{obj}\n")
    }

    /// Replays the file, oldest first. A missing file is empty; bad lines, unfinished last lines
    /// and other versions are skipped. The first record of a kind for an ID wins.
    pub fn load(&self) -> Result<Vec<Delivery>> {
        let bytes = match fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(Error::io("read", &self.path, e)),
        };
        let text = String::from_utf8_lossy(&bytes);
        let complete = text.ends_with('\n');
        let lines: Vec<&str> = text.split('\n').collect();
        let mut out: Vec<Delivery> = Vec::new();
        for (i, raw) in lines.iter().enumerate() {
            let line = raw.trim_end_matches('\r');
            if line.trim().is_empty() || (i + 1 == lines.len() && !complete) {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if v.get("v").and_then(Value::as_u64) != Some(DELIVERIES_VERSION) {
                continue;
            }
            let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
            let at = v.get("ts").and_then(Value::as_str).and_then(parse_ts);
            let (Some(id), Some(at)) = (text("id"), at) else {
                continue;
            };
            match v.get("type").and_then(Value::as_str) {
                Some("queued") => {
                    if out.iter().any(|d| d.id == id) {
                        continue;
                    }
                    out.push(Delivery {
                        id,
                        queued: at,
                        workspace: text("workspace").unwrap_or_default(),
                        session: text("session"),
                        ticket: text("ticket"),
                        title: text("title").unwrap_or_default(),
                        text: text("text").unwrap_or_default(),
                        answer: text("kind").as_deref() == Some("answer"),
                        status: DeliveryStatus::Pending,
                    });
                }
                Some(kind @ ("delivered" | "cancelled")) => {
                    if let Some(d) = out.iter_mut().find(|d| d.id == id && d.is_pending()) {
                        d.status = if kind == "delivered" {
                            DeliveryStatus::Delivered {
                                at,
                                terminal: v.get("terminal").and_then(Value::as_u64),
                            }
                        } else {
                            DeliveryStatus::Cancelled { at }
                        };
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    /// Queues the delivery of an accepted finding card, or of an answered agent Decision card
    /// (which carries its resolution). Queuing the same card again returns the first delivery,
    /// so a double click or a retry sends once; a different answer to it is refused.
    pub fn queue(&self, card: &Card) -> Result<Delivery> {
        let answer = card.meta["type"] == DECISION_META;
        let text = if answer {
            answer_text(card)
        } else {
            is_finding(card).then(|| finding_text(&card.meta))
        };
        let Some(text) = text else {
            return Err(Error::Card(format!(
                "card {} is neither a review finding nor an answered question",
                card.id
            )));
        };
        if let Some(d) = self.load()?.into_iter().find(|d| d.id == card.id) {
            if answer && d.text != text {
                return Err(Error::Card(format!(
                    "another answer to card {} is already queued: {}",
                    card.id, d.text
                )));
            }
            return Ok(d);
        }
        let now = OffsetDateTime::now_utc();
        let d = Delivery {
            id: card.id.clone(),
            queued: now,
            workspace: card.workspace.clone(),
            session: card.session.as_ref().map(|s| s.as_str().to_owned()),
            ticket: card.ticket.clone(),
            title: delivery_title(card),
            text,
            answer,
            status: DeliveryStatus::Pending,
        };
        let mut fields = json!({
            "id": d.id, "workspace": d.workspace, "session": d.session,
            "ticket": d.ticket, "title": d.title, "text": d.text,
        });
        if answer {
            fields["kind"] = json!("answer");
        }
        append_line(&self.path, &Self::line("queued", now, fields))?;
        Ok(d)
    }

    /// Records that `ids` were written to `terminal`.
    pub fn mark_delivered(&self, ids: &[String], terminal: Option<u64>) -> Result<()> {
        let now = OffsetDateTime::now_utc();
        for id in ids {
            append_line(
                &self.path,
                &Self::line("delivered", now, json!({"id": id, "terminal": terminal})),
            )?;
        }
        Ok(())
    }

    /// Gives up on a pending delivery. Fails for an unknown, delivered or cancelled one.
    pub fn cancel(&self, id: &str) -> Result<Delivery> {
        let all = self.load()?;
        let found = all
            .iter()
            .find(|d| d.id == id || (!id.is_empty() && d.id.starts_with(id)))
            .ok_or_else(|| Error::CardNotFound(id.to_owned()))?;
        if !found.is_pending() {
            return Err(Error::Card(format!(
                "the delivery of card {} is not pending",
                found.id
            )));
        }
        let now = OffsetDateTime::now_utc();
        append_line(
            &self.path,
            &Self::line("cancelled", now, json!({"id": found.id})),
        )?;
        let mut d = found.clone();
        d.status = DeliveryStatus::Cancelled { at: now };
        Ok(d)
    }
}

// ------------------------------------------------------------------------------------ deciding

/// What the terminal service says about a Session's terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermFacts {
    pub alive: bool,
    /// It was spawned as this Session's agent (`KILN_SESSION` matches), not as a shell.
    pub agent: bool,
    /// The program enabled bracketed paste.
    pub bracketed: bool,
}

/// The terminals Kiln owns, as far as delivery needs them (a fake in tests).
pub trait Terminals {
    fn facts(&self, terminal: u64, session: &str) -> Option<TermFacts>;
    /// What the user typed or pasted recently, oldest first (never Kiln's own writes).
    fn text_inputs(&self, terminal: u64) -> Vec<TextInput>;
    /// Writes `bytes` in one go. False when the terminal is gone.
    fn send(&self, terminal: u64, bytes: &[u8]) -> bool;
}

impl Terminals for TerminalService {
    fn facts(&self, terminal: u64, session: &str) -> Option<TermFacts> {
        let h = self.get(TerminalId(terminal))?;
        let spec = h.spec();
        let (bracketed, claude_left) = h.with_model(|m| {
            (
                m.mode().contains(TermMode::BRACKETED_PASTE),
                m.claude_left(),
            )
        });
        Some(TermFacts {
            alive: h.is_alive(),
            // A shell the agent was typed into counts only while the agent is seen in it, and
            // not once its screen is gone: the process ends a moment later.
            agent: !claude_left
                && matches!(h.agent_phase(), AgentPhase::None | AgentPhase::Running)
                && spec.program.is_some()
                && spec
                    .env
                    .iter()
                    .any(|(k, v)| k == "KILN_SESSION" && v == session),
            bracketed,
        })
    }

    fn text_inputs(&self, terminal: u64) -> Vec<TextInput> {
        self.get(TerminalId(terminal))
            .map(|h| h.text_inputs())
            .unwrap_or_default()
    }

    fn send(&self, terminal: u64, bytes: &[u8]) -> bool {
        match self.get(TerminalId(terminal)) {
            Some(h) if h.is_alive() => {
                h.write(bytes);
                true
            }
            _ => false,
        }
    }
}

/// Not now, but it may become possible by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// See [`SessionAttention::resumed_unprompted`].
    Resumed,
    /// No hook event yet: the agent may still show a start-up dialog.
    Starting,
    MidTurn,
    /// The agent's last event is very recent.
    Settling,
    /// Text was written a moment ago and the agent has not reacted yet.
    JustSent,
    /// A permission prompt is open: text plus Enter could answer it.
    Permission,
    /// A tool call has started and not reported back: a permission prompt may be on screen whose
    /// notification has not arrived yet.
    ToolOpen,
    /// The user typed or pasted into the terminal since the agent last got a prompt: the text
    /// would land in their draft (or an open menu).
    Draft,
    /// The agent asks a question.
    Question,
}

/// Not possible until the user does something (or never).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    NoSession,
    Ended,
    Elsewhere,
    TerminalClosed,
    /// The terminal is a plain shell, not the Session's agent.
    NotAgent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Send,
    Wait(Wait),
    Blocked(Block),
}

impl Verdict {
    /// Why a delivery is pending, for the card and the CLI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Send => "ready to send",
            Self::Wait(Wait::Starting) => "waiting for the agent to start",
            Self::Wait(Wait::Resumed) => {
                "the conversation was resumed; sent after your first message in it"
            }
            Self::Wait(Wait::MidTurn) => "the agent is working; sent when it is idle",
            Self::Wait(Wait::Settling) => "the agent just reported in; sent in a moment",
            Self::Wait(Wait::JustSent) => {
                "sent just now; the next one follows when the agent is idle"
            }
            Self::Wait(Wait::Permission) => "the agent waits at a permission prompt; not sent",
            Self::Wait(Wait::ToolOpen) => {
                "a tool call is running and may be waiting at a permission prompt; not sent"
            }
            Self::Wait(Wait::Draft) => {
                "you have unsent text in the terminal; sent after it with \"Send after my text\""
            }
            Self::Wait(Wait::Question) => "the agent is asking a question; not sent",
            Self::Blocked(Block::NoSession) => "no Session to send it to",
            Self::Blocked(Block::Ended) => "the Session has ended; not sent",
            Self::Blocked(Block::Elsewhere) => "the Session runs in another Kiln process; not sent",
            Self::Blocked(Block::TerminalClosed) => "the Session's terminal is closed; not sent",
            Self::Blocked(Block::NotAgent) => {
                "the terminal is a plain shell, not the agent; not sent"
            }
        }
    }

    /// The button that overrides this wait.
    pub fn send_now_label(self) -> &'static str {
        if self == Self::Wait(Wait::Draft) {
            "Send after my text"
        } else {
            "Send now"
        }
    }

    /// "Send now" may override this (the agent is busy, not at a prompt).
    pub fn forceable(self) -> bool {
        matches!(
            self,
            Self::Wait(Wait::MidTurn | Wait::Settling | Wait::Draft)
        )
    }
}

/// Everything [`decide`] looks at for one Session.
pub struct Facts<'a> {
    pub session: Option<&'a SessionRecord>,
    pub attention: Option<&'a SessionAttention>,
    /// `None` when the Session has no terminal or the service does not know it.
    pub term: Option<TermFacts>,
    /// The user's recent text input in that terminal.
    pub inputs: &'a [TextInput],
    pub own_pid: u32,
    pub now: OffsetDateTime,
    /// When text was last written to the Session's terminal by this process.
    pub last_sent: Option<OffsetDateTime>,
    /// The user asked to send now: skips the "agent is busy" waits, nothing else.
    pub force: bool,
}

/// Whether text may be written to the Session's terminal now. Order matters: what makes writing
/// wrong comes before what only makes it early.
pub fn decide(f: &Facts<'_>) -> Verdict {
    let Some(s) = f.session else {
        return Verdict::Blocked(Block::NoSession);
    };
    if s.state == SessionState::Ended {
        return Verdict::Blocked(Block::Ended);
    }
    if s.pid.is_some_and(|p| p != f.own_pid) {
        return Verdict::Blocked(Block::Elsewhere);
    }
    match f.term {
        None if s.state == SessionState::Starting => return Verdict::Wait(Wait::Starting),
        None => return Verdict::Blocked(Block::TerminalClosed),
        Some(t) if !t.alive => return Verdict::Blocked(Block::TerminalClosed),
        Some(t) if !t.agent => return Verdict::Blocked(Block::NotAgent),
        Some(_) => {}
    }
    let Some(a) = f.attention else {
        return Verdict::Wait(Wait::Starting);
    };
    if s.state == SessionState::Starting {
        return Verdict::Wait(Wait::Starting);
    }
    // Not forceable: a paste with Enter would answer Claude Code's resume dialog.
    if a.resumed_unprompted {
        return Verdict::Wait(Wait::Resumed);
    }
    match a.waiting.as_ref().map(|w| w.kind) {
        Some(WaitKind::Permission) => return Verdict::Wait(Wait::Permission),
        // An idle prompt arrives after the turn ended; any other input wait is a question.
        Some(WaitKind::Input) if !a.idle => return Verdict::Wait(Wait::Question),
        _ => {}
    }
    // A call without a result may be waiting for permission before its notification arrives.
    if a.open_tools > 0 {
        return Verdict::Wait(Wait::ToolOpen);
    }
    if let Some(sent) = f.last_sent
        && f.now - sent < SENT_GUARD
        && a.last_event.is_none_or(|e| e <= sent)
    {
        return Verdict::Wait(Wait::JustSent);
    }
    if !f.force {
        if !a.idle {
            return Verdict::Wait(Wait::MidTurn);
        }
        if has_draft(f.inputs, a) {
            return Verdict::Wait(Wait::Draft);
        }
        if a.last_event.is_some_and(|e| f.now - e < SETTLE) {
            return Verdict::Wait(Wait::Settling);
        }
    }
    Verdict::Send
}

/// Most characters one answer to a prompt or question can be (`1`, `y`, `n`).
pub const ANSWER_CHARS: u32 = 1;

/// True when the user has text sitting in the agent's input that was not sent yet. The rule:
/// text the user typed or pasted after the last `UserPromptSubmit` is a draft, except text typed
/// during a tool call that showed a permission prompt or question when it is at most
/// [`ANSWER_CHARS`] characters in total (that is an answer such as `1` or `y`, not a draft). Keys
/// that cannot make text (Enter, Esc, arrows, Backspace, Ctrl/Alt combinations) never count. When
/// in doubt it holds: a longer text in the window, or any text outside it, is a draft.
///
/// Known misjudgements: a one-character draft typed while a prompt is open is taken for an
/// answer (text is sent over it); a typed answer longer than a character (for example feedback
/// for a rejected call) is taken for a draft, which holds delivery until the next prompt (Send
/// after my text overrides); an open menu or a draft the user erased with Backspace still counts;
/// slash commands that fire no prompt event keep counting until the next prompt.
pub fn has_draft(inputs: &[TextInput], a: &SessionAttention) -> bool {
    let mut left: Vec<&TextInput> = inputs
        .iter()
        .filter(|i| a.last_prompt.is_none_or(|p| i.at > p))
        .collect();
    for &(from, to) in &a.answer_windows {
        let inside = |i: &&TextInput| i.at >= from && i.at <= to;
        let total: u32 = left.iter().filter(|i| inside(i)).map(|i| i.chars).sum();
        if total <= ANSWER_CHARS {
            left.retain(|i| !inside(i));
        }
    }
    !left.is_empty()
}

/// The Session a delivery goes to: the one named, else the Ticket's newest Session that has not
/// ended (same Workspace).
pub fn target_session<'a>(
    d: &Delivery,
    sessions: &'a [SessionRecord],
) -> Option<&'a SessionRecord> {
    if let Some(id) = &d.session {
        return sessions.iter().find(|s| s.id == *id);
    }
    let ticket = d.ticket.as_deref()?;
    sessions
        .iter()
        .filter(|s| s.workspace == d.workspace && s.state != SessionState::Ended)
        .filter(|s| matches!(&s.binding, Binding::Ticket(t) if t.eq_ignore_ascii_case(ticket)))
        .max_by_key(|s| s.started_at)
}

// ---------------------------------------------------------------------------------------- pump

pub struct Env<'a> {
    pub dirs: &'a Dirs,
    pub sessions: &'a [SessionRecord],
    pub attention: &'a HashMap<String, SessionAttention>,
    pub own_pid: u32,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub session: String,
    pub terminal: u64,
    /// The cards (deliveries) in the paste.
    pub ids: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub sent: Vec<Sent>,
    /// Why each delivery that is still pending is pending.
    pub pending: HashMap<String, Verdict>,
}

/// Sends pending deliveries when it is safe. Keep one per process.
#[derive(Debug, Default)]
pub struct Pump {
    last_sent: HashMap<String, OffsetDateTime>,
    /// Written, but possibly not recorded yet (a failed append must not send twice).
    done: HashSet<String>,
}

impl Pump {
    /// One pass over the pending deliveries. `force` names a delivery the user asked to send now.
    pub fn run(
        &mut self,
        env: &Env<'_>,
        terms: &dyn Terminals,
        force: Option<&str>,
    ) -> Result<Report> {
        let store = DeliveryStore::for_dirs(env.dirs);
        let mut report = Report::default();
        let mut groups: Vec<(&SessionRecord, Vec<Delivery>)> = Vec::new();
        for d in store.load()?.into_iter().filter(Delivery::is_pending) {
            if self.done.contains(&d.id) {
                continue;
            }
            let Some(s) = target_session(&d, env.sessions) else {
                report
                    .pending
                    .insert(d.id, Verdict::Blocked(Block::NoSession));
                continue;
            };
            match groups.iter_mut().find(|(g, _)| g.id == s.id) {
                Some((_, list)) => list.push(d),
                None => groups.push((s, vec![d])),
            }
        }
        for (s, mut list) in groups {
            // Answers go first: the agent asked for them.
            list.sort_by_key(|d| !d.answer);
            let term = s.terminal.and_then(|t| terms.facts(t, &s.id));
            let inputs = s.terminal.map(|t| terms.text_inputs(t)).unwrap_or_default();
            let forced = force.is_some_and(|f| list.iter().any(|d| d.id == f));
            let verdict = decide(&Facts {
                session: Some(s),
                attention: env.attention.get(&s.id),
                term,
                inputs: &inputs,
                own_pid: env.own_pid,
                now: env.now,
                last_sent: self.last_sent.get(&s.id).copied(),
                force: forced,
            });
            let (Verdict::Send, Some(t), Some(terminal)) = (verdict, term, s.terminal) else {
                for d in list {
                    report.pending.insert(d.id, verdict);
                }
                continue;
            };
            // As many as fit in one paste, answers then findings, oldest first; at least one.
            let mut answers: Vec<&str> = Vec::new();
            let mut findings: Vec<&str> = Vec::new();
            let mut ids: Vec<String> = Vec::new();
            let mut used = 0;
            for d in &list {
                let len = d.text.chars().count() + 4;
                if !ids.is_empty() && used + len > BATCH_CHARS {
                    break;
                }
                used += len;
                if d.answer {
                    answers.push(&d.text);
                } else {
                    findings.push(&d.text);
                }
                ids.push(d.id.clone());
            }
            let bytes = encode(&compose(&answers, &findings), t.bracketed);
            if !terms.send(terminal, &bytes) {
                for d in list {
                    report
                        .pending
                        .insert(d.id, Verdict::Blocked(Block::TerminalClosed));
                }
                continue;
            }
            self.done.extend(ids.iter().cloned());
            self.last_sent.insert(s.id.clone(), env.now);
            store.mark_delivered(&ids, Some(terminal))?;
            for d in list.iter().filter(|d| !ids.contains(&d.id)) {
                report
                    .pending
                    .insert(d.id.clone(), Verdict::Wait(Wait::JustSent));
            }
            report.sent.push(Sent {
                session: s.id.clone(),
                terminal,
                ids,
            });
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
