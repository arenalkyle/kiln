//! Session result Info cards (8.1): when a Session ends and its Ticket has result cards on, one
//! Info card carries the agent's final message and a facts line (duration, files changed, exit
//! status). Sub-agents never get cards. Attaching the result to the Working Doc lives in
//! [`crate::attach`]. Formats: `docs/FORMATS.md`, "Cards".

use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::cards::{Card, CardKind, CardLog, CardOption, CardStore};
use crate::decide;
use crate::dirs::Dirs;
use crate::drift::short_id;
use crate::error::Result;
use crate::events::{Entry, HookKind, SnapKind, format_ts, parse_line};
use crate::git::diff;
use crate::index::Index;
use crate::result_record::{ResultDraft, check, copy_pictures, plain_text, prune_pictures};
use crate::session::{Binding, SessionId, SessionRecord, SessionState};
use crate::settings::Settings;
use crate::ticket_prefs::TicketPrefs;
use crate::workspace::Workspace;

/// `meta.type` of result cards.
pub const META_TYPE: &str = "session_result";
/// How much of a transcript is read, counted from its end.
pub const TRANSCRIPT_TAIL: u64 = 1024 * 1024;
/// Longest result text a card keeps (characters).
pub const MAX_RESULT_CHARS: usize = 20_000;
/// A Session that ended longer ago than this never gets a result card (switching the toggle
/// on does not dig up old Sessions).
pub const RAISE_WINDOW: Duration = Duration::from_secs(24 * 3600);

/// True for a result card.
pub fn is_result(card: &Card) -> bool {
    card.meta.get("type").and_then(Value::as_str) == Some(META_TYPE)
}

/// Where the result text came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultSource {
    /// `last_assistant_message` of the final `Stop` payload.
    StopPayload,
    /// The last assistant text message in the transcript.
    Transcript,
}

impl ResultSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StopPayload => "stop_payload",
            Self::Transcript => "transcript",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultText {
    pub text: String,
    pub source: ResultSource,
}

/// The text of the last assistant message with text in a Claude Code transcript (JSON lines).
/// Only the last [`TRANSCRIPT_TAIL`] bytes are read; lines that do not parse (including a
/// partial first or last line) are skipped, as are sub-agent (`isSidechain`) messages, thinking
/// and tool calls.
///
/// At `let cut = body`: The first line is probably cut in half.
pub fn last_assistant_text(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(TRANSCRIPT_TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(TRANSCRIPT_TAIL).read_to_end(&mut bytes).ok()?;
    let mut body: &[u8] = &bytes;
    if start > 0 {
        let cut = body
            .iter()
            .position(|b| *b == b'\n')
            .map_or(body.len(), |i| i + 1);
        body = &body[cut..];
    }
    body.split(|b| *b == b'\n').rev().find_map(|line| {
        let v: Value = serde_json::from_slice(line.trim_ascii()).ok()?;
        assistant_text(&v)
    })
}

fn assistant_text(v: &Value) -> Option<String> {
    let message = v.get("message")?;
    let role = message.get("role").and_then(Value::as_str);
    let ty = v.get("type").and_then(Value::as_str);
    if ty != Some("assistant") && role != Some("assistant") {
        return None;
    }
    if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let text = match message.get("content")? {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The final assistant message of the main agent in a Session's event log: the
/// `last_assistant_message` of its last main-agent `Stop` when it has one, else the last
/// assistant text in the transcript named by the last `transcript_path` seen on a main-agent
/// `Stop` or `SessionEnd`. Sub-agent events never count.
pub fn extract_from_log(log: &Path) -> Option<ResultText> {
    let file = fs::File::open(log).ok()?;
    let mut reader = BufReader::new(file);
    let mut message: Option<String> = None;
    let mut transcript: Option<String> = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).ok()? == 0 {
            break;
        }
        let text = String::from_utf8_lossy(&line);
        if !(text.contains("Stop") || text.contains("SessionEnd")) {
            continue;
        }
        let Ok(rec) = parse_line(text.trim_end()) else {
            continue;
        };
        let Entry::Hook(h) = rec.entry else { continue };
        if h.subagent {
            continue;
        }
        let is_stop = matches!(h.kind, HookKind::Stop);
        if !is_stop && !matches!(h.kind, HookKind::SessionEnd { .. }) {
            continue;
        }
        if is_stop {
            message = h
                .raw
                .get("last_assistant_message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_owned);
        }
        if let Some(p) = h.raw.get("transcript_path").and_then(Value::as_str)
            && !p.is_empty()
        {
            transcript = Some(p.to_owned());
        }
    }
    if let Some(text) = message {
        return Some(ResultText {
            text,
            source: ResultSource::StopPayload,
        });
    }
    let text = last_assistant_text(Path::new(&transcript?))?;
    Some(ResultText {
        text,
        source: ResultSource::Transcript,
    })
}

/// `text` cut to at most `max` characters, with a note when it was cut. Deterministic.
pub fn cap_text(text: &str, max: usize) -> (String, bool) {
    let total = text.chars().count();
    if total <= max {
        return (text.to_owned(), false);
    }
    let mut out: String = text.chars().take(max).collect();
    out.truncate(out.trim_end().len());
    out.push_str(&format!("\n\n[{} more characters not shown]", total - max));
    (out, true)
}

/// "42s", "5m 03s", "1h 02m".
pub fn format_duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {:02}s", secs / 60, secs % 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
    }
}

/// What a Session changed, as the facts line needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesFact {
    /// No usable pair of snapshots (outside git, or snapshots missing or pruned).
    Unknown,
    /// Zero files is normal.
    Changed {
        files: usize,
        added: u64,
        removed: u64,
    },
}

/// "Duration 5m 03s, 3 files changed (+40 -5), exit 0".
pub fn facts_line(
    duration_secs: Option<u64>,
    files: FilesFact,
    exit_code: Option<u32>,
    end_reason: Option<&str>,
) -> String {
    let mut parts = Vec::new();
    if let Some(s) = duration_secs {
        parts.push(format!("Duration {}", format_duration(s)));
    }
    parts.push(match files {
        FilesFact::Unknown => "changes unknown (no snapshots)".to_owned(),
        FilesFact::Changed { files: 0, .. } => "no code changes".to_owned(),
        FilesFact::Changed {
            files,
            added,
            removed,
        } => format!(
            "{files} file{} changed (+{added} -{removed})",
            if files == 1 { "" } else { "s" }
        ),
    });
    parts.push(match (exit_code, end_reason) {
        (Some(c), _) => format!("exit {c}"),
        (None, Some(r)) => format!("ended ({r})"),
        (None, None) => "ended".to_owned(),
    });
    parts.join(", ")
}

/// The files changed by a Session, from its start and end snapshots.
pub fn files_fact(index: &Index, session: &str) -> FilesFact {
    let Ok(rows) = index.snapshots(session) else {
        return FilesFact::Unknown;
    };
    let pick = |kind| rows.iter().find(|r| r.kind == kind && r.is_ok());
    let (Some(start), Some(end)) = (pick(SnapKind::Start), pick(SnapKind::End)) else {
        return FilesFact::Unknown;
    };
    match diff::summary(Path::new(&start.common), &start.commit, &end.commit) {
        Ok(files) => {
            let (added, removed) = diff::totals(&files);
            FilesFact::Changed {
                files: files.len(),
                added,
                removed,
            }
        }
        Err(_) => FilesFact::Unknown,
    }
}

/// When the Session ended, else its last event, else its start.
pub fn ended_at(s: &SessionRecord) -> OffsetDateTime {
    s.ended_at.or(s.last_event_at).unwrap_or(s.started_at)
}

/// The facts line of a Session.
pub fn facts_for(index: &Index, s: &SessionRecord) -> String {
    let end = s.ended_at.or(s.last_event_at);
    let duration = end.and_then(|e| u64::try_from((e - s.started_at).whole_seconds()).ok());
    facts_line(
        duration,
        files_fact(index, &s.id),
        s.exit_code,
        s.end_reason.as_deref(),
    )
}

/// The Info card for an ended Session. `result` is `None` when the agent left no final message
/// (the card says so and offers no `attach`).
pub fn result_card(s: &SessionRecord, result: Option<&ResultText>, facts: &str) -> Card {
    let label = s.binding.label();
    let mut card = Card::new(
        CardKind::Info,
        format!("Session {} finished: {label}", short_id(&s.id)),
        s.workspace.clone(),
    );
    let (body, truncated) = match result {
        Some(r) => cap_text(&r.text, MAX_RESULT_CHARS),
        None => ("The agent left no final message.".to_owned(), false),
    };
    card.body_md = body;
    card.options = Vec::new();
    if result.is_some() && s.binding != Binding::Scratch {
        card.options.push(CardOption {
            key: "attach".into(),
            label: "Attach to Working Doc".into(),
            ..Default::default()
        });
    }
    card.options.push(CardOption {
        key: "dismiss".into(),
        label: "Dismiss".into(),
        ..Default::default()
    });
    card.session = SessionId::parse(&s.id).ok();
    card.ticket = s.binding.id().map(str::to_owned);
    card.meta = json!({
        "type": META_TYPE,
        "binding": s.binding.to_json(),
        "facts": facts,
        "has_text": result.is_some(),
        "source": result.map(|r| r.source.as_str()),
        "truncated": truncated,
        "ended": format_ts(ended_at(s)),
        "exit_code": s.exit_code,
    });
    card
}

#[derive(Debug)]
pub enum HandIn {
    Refused(Vec<String>),
    Valid,
    Written(Vec<Card>),
}

pub fn hand_in(
    store: &CardStore,
    ws: &Workspace,
    index: &Index,
    session: &SessionRecord,
    draft: &ResultDraft,
    base: &Path,
    write: bool,
) -> Result<HandIn> {
    let bound = session.binding.id();
    let known = |id: &str| bound == Some(id) || index.resolve(id).is_ok();
    let checked = match check(draft, base, &decide::roots(session)?, &known) {
        Ok(checked) => checked,
        Err(rules) => return Ok(HandIn::Refused(rules)),
    };
    if !write {
        return Ok(HandIn::Valid);
    }
    let ticket = checked
        .ticket()
        .or(bound)
        .map(|t| match index.resolve(t) {
            Ok(found)
                if !matches!(&session.binding, Binding::External { id, .. } if id == t) =>
            {
                found.id.to_string()
            }
            _ => t.to_owned(),
        });

    let _lock = decide::lock(store)?;
    let log = store.load()?;
    let open = log.open().find(|c| {
        c.meta["handed"] == true
            && c.result
                .as_ref()
                .is_some_and(|r| r.facts.sessions.contains(&session.id))
    });
    let replacing = open.is_some();
    let mut card = open
        .cloned()
        .unwrap_or_else(|| Card::new(CardKind::Info, "", session.workspace.clone()));
    let mut record = copy_pictures(ws, &card.id, &checked)?;
    record.facts.tickets = ticket.iter().cloned().collect();
    record.facts.sessions = vec![session.id.clone()];
    card.title = record.content.headline.clone();
    card.body_md = plain_text(&record.content, &record.parts);
    card.ticket = ticket;
    card.meta = json!({
        "type": META_TYPE,
        "binding": session.binding.to_json(),
        "handed": true,
        "has_text": true,
    });
    if !replacing {
        card.session = SessionId::parse(&session.id).ok();
        let attach = (session.binding != Binding::Scratch).then(|| CardOption {
            key: "attach".into(),
            label: "Attach to Working Doc".into(),
            ..Default::default()
        });
        let dismiss = CardOption {
            key: "dismiss".into(),
            label: "Got it".into(),
            ..Default::default()
        };
        card.options = attach.into_iter().chain([dismiss]).collect();
    }
    card.result = Some(record);
    if replacing {
        store.append_result(&card)?;
    } else {
        store.append_created(&card)?;
    }
    if let Some(record) = &card.result {
        prune_pictures(ws, &card.id, record);
    }
    Ok(HandIn::Written(vec![store.load()?.find(&card.id)?.clone()]))
}

/// True when the log already holds a result card for `session` (open or resolved).
pub fn has_card(log: &CardLog, session: &str) -> bool {
    log.cards
        .iter()
        .any(|c| is_result(c) && c.session.as_ref().is_some_and(|s| s.as_str() == session))
}

/// The result card of `session`, if any.
pub fn card_of<'a>(log: &'a CardLog, session: &str) -> Option<&'a Card> {
    log.cards
        .iter()
        .find(|c| is_result(c) && c.session.as_ref().is_some_and(|s| s.as_str() == session))
}

/// Whether result cards are on for `binding`: the Ticket's or External ticket's toggle, or the
/// global `scratch_result_cards` Setting for Scratch.
pub fn enabled(index: &Index, prefs: &TicketPrefs, settings: &Settings, binding: &Binding) -> bool {
    match binding.id() {
        Some(id) => prefs.result_cards(index.workspace(), id),
        None => settings.scratch_result_cards,
    }
}

/// Raises the result card of every Session of this Workspace that ended within
/// [`RAISE_WINDOW`] of `now`, ran at least one agent event, has result cards on and has no card
/// yet. Returns the new cards. Call after end snapshots were taken, so the facts line knows the
/// files changed.
pub fn raise(index: &Index, dirs: &Dirs, now: OffsetDateTime) -> Result<Vec<Card>> {
    let mut candidates: Vec<SessionRecord> = index
        .sessions()?
        .into_iter()
        .filter(|s| s.state == SessionState::Ended && s.events > 0)
        .filter(|s| now - ended_at(s) <= RAISE_WINDOW)
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    candidates.sort_by(|a, b| a.id.cmp(&b.id));
    let store = CardStore::new(dirs.cards_file());
    let mut log = store.load()?;
    let prefs = TicketPrefs::load(dirs);
    let settings = Settings::load_from(dirs).unwrap_or_default();
    let mut created = Vec::new();
    for s in candidates {
        if has_card(&log, &s.id) || !enabled(index, &prefs, &settings, &s.binding) {
            continue;
        }
        let result = extract_from_log(&dirs.events_dir().join(format!("{}.jsonl", s.id)));
        let card = result_card(&s, result.as_ref(), &facts_for(index, &s));
        store.append_created(&card)?;
        log.cards.push(card.clone());
        created.push(card);
    }
    Ok(created)
}
