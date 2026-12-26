//! Session result Info cards (8.1): when a Session ends and result cards are on, one Info card
//! carries the agent's final message and a facts line (duration, files changed, exit
//! status). Sub-agents never get cards. Attaching the result to the Working Doc lives in
//! [`crate::attach`]. Formats: `docs/FORMATS.md`, "Cards".

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::activity::{ActivityTracker, context_for};
use crate::cards::{Card, CardKind, CardLog, CardOption, CardStore};
use crate::checks::Outcome;
use crate::decide;
use crate::digest::DigestTracker;
use crate::dirs::Dirs;
use crate::drift::short_id;
use crate::error::{Error, Result};
use crate::events::{Entry, HookKind, SnapKind, format_ts, parse_line};
use crate::git::diff;
use crate::index::Index;
use crate::page_shots;
use crate::result_record::{
    CheckedResult, Content, HEADLINE_CHARS, ResultDraft, ResultFacts, ResultRecord, check,
    copy_pairs, copy_pictures, merge_content, merge_parts, plain_text, prune_pictures,
};
use crate::retro::{PRICES_DATE, TokenCounts, list_cost_micros};
use crate::session::{Binding, SessionId, SessionRecord, SessionState, is_ghost};
use crate::settings::Settings;
use crate::ticket::TicketId;
use crate::ticket_prefs::TicketPrefs;
use crate::ticket_usage::UsageCounter;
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
    diffed(&start.common, &start.commit, &end.commit)
}

type Commits = (String, String, String);

static DIFFED: Mutex<BTreeMap<Commits, FilesFact>> = Mutex::new(BTreeMap::new());

fn diffed(common: &str, from: &str, to: &str) -> FilesFact {
    let key = (common.to_owned(), from.to_owned(), to.to_owned());
    let seen = || DIFFED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(fact) = seen().get(&key) {
        return *fact;
    }
    let Ok(files) = diff::summary(Path::new(common), from, to) else {
        return FilesFact::Unknown;
    };
    let (added, removed) = diff::totals(&files);
    let fact = FilesFact::Changed {
        files: files.len(),
        added,
        removed,
    };
    seen().insert(key, fact);
    fact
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
        label: "Got it".into(),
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
    let entries = entries(index, session, &checked);

    let _lock = decide::lock(store)?;
    let log = store.load()?;
    let holder = log
        .open()
        .find(|c| carries(c, &session.id))
        .map(|c| c.id.clone());
    let cards: Vec<(Card, bool)> = entries
        .iter()
        .enumerate()
        .map(|(i, (ticket, _))| {
            let workspace = &session.workspace;
            let found = target(&log, workspace, ticket.as_deref(), &session.id).or_else(|| {
                (i == 0 && ticket.is_some())
                    .then(|| target(&log, workspace, None, &session.id))
                    .flatten()
            });
            match found {
                Some(card) => (card.clone(), true),
                None => (Card::new(CardKind::Info, "", workspace.clone()), false),
            }
        })
        .collect();
    let carrier = holder.unwrap_or_else(|| cards[0].0.id.clone());
    let mut written = Vec::new();
    for (i, ((mut card, existing), (ticket, group))) in cards.into_iter().zip(&entries).enumerate()
    {
        let mut record = copy_pictures(ws, &card.id, &checked)?;
        let next = card.meta.get("parts_next").and_then(Value::as_u64);
        let mut next = next.and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        record.parts.retain(|p| {
            let at = p
                .ticket
                .as_deref()
                .and_then(|t| entries.iter().position(|(_, group)| holds(index, group, t)));
            at.unwrap_or(0) == i
        });
        if let Some(old) = card.result.take() {
            if old.facts.sessions.iter().any(|s| *s != session.id) {
                record.content = merge_content(old.content, record.content);
            }
            record.parts = merge_parts(old.parts, record.parts, &mut next);
            record.facts = old.facts;
        }
        for id in group {
            push_new(&mut record.facts.tickets, id);
        }
        record.facts.sessions.retain(|s| *s != session.id);
        record.facts.sessions.push(session.id.clone());

        let mut meta = card.meta.as_object().cloned().unwrap_or_default();
        meta.insert("type".into(), json!(META_TYPE));
        meta.insert("binding".into(), session.binding.to_json());
        meta.insert("handed".into(), json!(true));
        meta.insert("has_text".into(), json!(true));
        meta.insert("text_session".into(), json!(session.id));
        if next > 0 {
            meta.insert("parts_next".into(), json!(next));
        } else {
            meta.remove("parts_next");
        }
        card.meta = Value::Object(meta);
        let mut shared: Vec<String> = listed(&card, "shared_sessions")
            .into_iter()
            .filter(|s| *s != session.id)
            .map(str::to_owned)
            .collect();
        if card.id != carrier {
            shared.push(session.id.clone());
        }
        record.facts.shared = record.facts.cost_micros.is_none() && !shared.is_empty();
        card.meta["shared_sessions"] = json!(shared);

        card.title = record.content.headline.clone();
        card.body_md = plain_text(&record.content, &record.parts);
        card.ticket = ticket.clone();
        let attach = session.binding != Binding::Scratch || has_option(&card, "attach");
        card.options = options(attach);
        if !existing {
            card.session = SessionId::parse(&session.id).ok();
        }
        card.result = Some(record);
        if existing {
            store.append_result(&card)?;
            store.put_aside(&card.id, false)?;
        } else {
            store.append_created(&card)?;
        }
        if let Some(record) = &card.result {
            prune_pictures(ws, &card.id, record);
        }
        written.push(card.id);
    }
    let log = store.load()?;
    written
        .iter()
        .map(|id| log.find(id).cloned())
        .collect::<Result<_>>()
        .map(HandIn::Written)
}

pub fn hold(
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
    let ticket = bound.ok_or_else(|| Error::Card("the Session has no Ticket".to_owned()))?;
    let _lock = decide::lock(store)?;
    let folder = SessionId::generate().to_string();
    let record = copy_pictures(ws, &folder, &checked)?;
    store.append_ghost_result(&session.workspace, ticket, &session.id, &record.content)?;
    Ok(HandIn::Written(Vec::new()))
}

fn entries(
    index: &Index,
    session: &SessionRecord,
    checked: &CheckedResult,
) -> Vec<(Option<String>, Vec<String>)> {
    let mut named: Vec<&str> = checked
        .ticket()
        .into_iter()
        .chain(checked.part_tickets())
        .collect();
    if named.is_empty() {
        named.extend(session.binding.id());
    }
    let mut ids = Vec::new();
    let mut other = Vec::new();
    for name in named {
        match ticket_of(index, &session.binding, name) {
            Some(id) => ids.push(id),
            None => push_new(&mut other, name),
        }
    }
    let mut entries: Vec<(Option<String>, Vec<String>)> = home(index, &ids)
        .into_iter()
        .filter(|(at, _)| at.is_some())
        .map(|(at, group)| {
            (
                at.map(|id| id.to_string()),
                group.iter().map(ToString::to_string).collect(),
            )
        })
        .collect();
    entries.extend(
        other
            .into_iter()
            .map(|name| (Some(name.clone()), vec![name])),
    );
    if entries.is_empty() {
        entries.push((None, Vec::new()));
    }
    entries
}

fn is_external(binding: &Binding, name: &str) -> bool {
    matches!(binding, Binding::External { id, .. } if id == name)
}

fn ticket_of(index: &Index, binding: &Binding, name: &str) -> Option<TicketId> {
    if is_external(binding, name) {
        return None;
    }
    index.resolve(name).ok().map(|found| found.id)
}

fn holds(index: &Index, group: &[String], name: &str) -> bool {
    let id = index.resolve(name).map(|found| found.id.to_string());
    group
        .iter()
        .any(|g| g.eq_ignore_ascii_case(name) || id.as_ref().is_ok_and(|id| g == id))
}

pub fn home(index: &Index, tickets: &[TicketId]) -> Vec<(Option<TicketId>, Vec<TicketId>)> {
    let mut groups: Vec<(Vec<TicketId>, Vec<TicketId>)> = Vec::new();
    for id in tickets {
        let mut chain = vec![id.clone()];
        while let Some(parent) = index
            .resolve(&chain[0].to_string())
            .ok()
            .and_then(|t| t.parent)
        {
            if chain.contains(&parent) {
                break;
            }
            chain.insert(0, parent);
        }
        match groups.iter_mut().find(|(common, _)| common[0] == chain[0]) {
            Some((common, members)) => {
                let same = common.iter().zip(&chain).take_while(|(a, b)| a == b);
                let same = same.count();
                common.truncate(same);
                if !members.contains(id) {
                    members.push(id.clone());
                }
            }
            None => groups.push((chain, vec![id.clone()])),
        }
    }
    if groups.is_empty() {
        return vec![(None, Vec::new())];
    }
    groups
        .into_iter()
        .map(|(common, members)| (common.last().cloned(), members))
        .collect()
}

fn listed<'a>(card: &'a Card, key: &str) -> Vec<&'a str> {
    let list = card.meta.get(key).and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn push_new(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|have| have == item) {
        list.push(item.to_owned());
    }
}

fn names(card: &Card, session: &str) -> bool {
    card.session.as_ref().is_some_and(|s| s.as_str() == session)
        || card
            .result
            .as_ref()
            .is_some_and(|r| r.facts.sessions.iter().any(|s| s == session))
}

fn carries(card: &Card, session: &str) -> bool {
    is_result(card) && names(card, session) && !listed(card, "shared_sessions").contains(&session)
}

fn target<'a>(
    log: &'a CardLog,
    workspace: &str,
    ticket: Option<&str>,
    session: &str,
) -> Option<&'a Card> {
    let joinable = |c: &&Card| {
        is_result(c)
            && c.workspace == workspace
            && c.result.as_ref().is_some_and(|r| r.tree.is_none())
            && c.meta.get("ghost_root").is_none()
            && match (c.ticket.as_deref(), ticket) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                (None, None) => names(c, session),
                _ => false,
            }
    };
    log.open()
        .filter(joinable)
        .find(|c| names(c, session))
        .or_else(|| log.open().find(joinable))
}

fn has_option(card: &Card, key: &str) -> bool {
    card.options.iter().any(|o| o.key == key)
}

pub(crate) fn options(attach: bool) -> Vec<CardOption> {
    let option = |key: &str, label: &str| CardOption {
        key: key.into(),
        label: label.into(),
        ..Default::default()
    };
    attach
        .then(|| option("attach", "Attach to Working Doc"))
        .into_iter()
        .chain([option("dismiss", "Got it")])
        .collect()
}

pub fn card_of<'a>(log: &'a CardLog, session: &str) -> Option<&'a Card> {
    let mut named = log
        .cards
        .iter()
        .filter(|c| is_result(c) && names(c, session));
    let first = named.next()?;
    if first.is_open() {
        return Some(first);
    }
    Some(named.find(|c| c.is_open()).unwrap_or(first))
}

pub fn enabled(index: &Index, prefs: &TicketPrefs, settings: &Settings, binding: &Binding) -> bool {
    settings.result_cards
        && binding
            .id()
            .is_none_or(|id| prefs.result_cards(index.workspace(), id))
}

pub(crate) fn session_facts(index: &Index, dirs: &Dirs, s: &SessionRecord) -> ResultFacts {
    let end = s.ended_at.or(s.last_event_at);
    let secs = end.and_then(|e| u64::try_from((e - s.started_at).whole_seconds()).ok());
    let files = match files_fact(index, &s.id) {
        FilesFact::Unknown => None,
        FilesFact::Changed {
            files,
            added,
            removed,
        } => Some((files, added, removed)),
    };
    let sessions = index.sessions().unwrap_or_default();
    let models = UsageCounter::default()
        .session_total(index.workspace(), dirs, &sessions, &s.id)
        .unwrap_or_default();
    let tokens: u64 = models
        .values()
        .map(|t| t.input + t.output + t.cache_creation + t.cache_read)
        .sum();
    let cost_micros = models
        .iter()
        .map(|(model, t)| {
            let counts = TokenCounts {
                input: t.input,
                cache_write: t.cache_creation,
                cache_read: t.cache_read,
                output: t.output,
            };
            list_cost_micros(model, &counts)
        })
        .sum::<Option<u64>>()
        .filter(|_| tokens > 0);
    ResultFacts {
        cost_micros,
        prices: cost_micros.map(|_| PRICES_DATE.to_owned()),
        tokens: (tokens > 0).then_some(tokens),
        secs,
        files,
        checks: checks(index, dirs, s),
        ..ResultFacts::default()
    }
}

fn checks(index: &Index, dirs: &Dirs, s: &SessionRecord) -> Option<(u64, u64)> {
    let root = context_for(index, s).root;
    let mut tracker = DigestTracker::new(&root, index.workspace().checks().0);
    let _ = tracker.refresh(&dirs.events_dir().join(format!("{}.jsonl", s.id)));
    let mut seen = Vec::new();
    let mut counts = (0, 0);
    for run in tracker.digest().checks {
        let passed = match run.outcome {
            Outcome::Pass => true,
            Outcome::Fail => false,
            _ => continue,
        };
        let key = (run.kind, run.scope);
        if !seen.contains(&key) {
            seen.push(key);
            if passed {
                counts.0 += 1;
            } else {
                counts.1 += 1;
            }
        }
    }
    (!seen.is_empty()).then_some(counts)
}

pub(crate) fn add_facts(total: &mut ResultFacts, one: ResultFacts, first: bool) {
    let add = |a: Option<u64>, b: Option<u64>| {
        if first {
            b
        } else {
            a.zip(b).map(|(a, b)| a + b)
        }
    };
    total.secs = add(total.secs, one.secs);
    total.tokens = add(total.tokens, one.tokens);
    total.cost_micros = add(total.cost_micros, one.cost_micros);
    total.files = if first {
        one.files
    } else {
        total
            .files
            .zip(one.files)
            .map(|(a, b)| (a.0 + b.0, a.1 + b.1, a.2 + b.2))
    };
    total.checks = one.checks;
    total.prices = total.cost_micros.and(one.prices.or(total.prices.take()));
}

fn settle(index: &Index, card: &mut Card, s: &SessionRecord, one: &ResultFacts) {
    let mut settled: Vec<String> = listed(card, "settled")
        .into_iter()
        .map(str::to_owned)
        .collect();
    let shared = listed(card, "shared_sessions");
    let alone = !shared.contains(&s.id.as_str());
    let any_shared = !shared.is_empty();
    let paid_before = settled.iter().any(|id| !shared.contains(&id.as_str()));
    let Some(record) = &mut card.result else {
        return;
    };
    let total = &mut record.facts;
    let kept = (total.cost_micros, total.tokens, total.prices.clone());
    add_facts(total, one.clone(), settled.is_empty());
    if !alone {
        (total.cost_micros, total.tokens, total.prices) = kept;
    } else if !paid_before {
        total.cost_micros = one.cost_micros;
        total.tokens = one.tokens;
        total.prices = one.prices.clone();
    }
    total.shared = total.cost_micros.is_none() && any_shared;
    push_new(&mut total.sessions, &s.id);
    push_new(&mut settled, &s.id);
    card.meta["settled"] = json!(settled);
    if let Some(at) = s.last_event_at {
        card.meta["settled_at"][s.id.as_str()] = json!(format_ts(at));
    }

    let bound = Binding::from_json(&card.meta["binding"]).unwrap_or(Binding::Scratch);
    let resolves = |id: &str, binding: &Binding| {
        is_external(binding, id)
            || index
                .resolve(id)
                .is_ok_and(|found| found.id.to_string().eq_ignore_ascii_case(id))
    };
    if card.ticket.as_deref().is_some_and(|t| !resolves(t, &bound)) {
        let fallback = s.binding.id().filter(|id| resolves(id, &s.binding));
        card.ticket = fallback.map(str::to_owned);
    }
}

fn page_pictures(index: &Index, dirs: &Dirs, s: &SessionRecord, card: &mut Card) {
    let Some(record) = &mut card.result else {
        return;
    };
    let mut contents =
        std::iter::once(&record.content).chain(record.parts.iter().map(|p| &p.content));
    let folder = dirs.page_shots_dir(&s.id);
    if contents.any(|c| !c.pictures.is_empty()) || !folder.is_dir() {
        return;
    }
    let mut activity = ActivityTracker::new(context_for(index, s));
    let _ = activity.refresh(&dirs.events_dir().join(format!("{}.jsonl", s.id)));
    let pairs = page_shots::compare(&folder, &page_shots::edit_times(activity.entries()));
    if let Ok(pictures) = copy_pairs(index.workspace(), &card.id, &pairs) {
        record.content.pictures = pictures;
    }
}

fn last_main_at(log: &Path, word: &str, wanted: fn(&HookKind) -> bool) -> Option<OffsetDateTime> {
    let reader = BufReader::new(fs::File::open(log).ok()?);
    reader
        .split(b'\n')
        .map_while(std::result::Result::ok)
        .filter_map(|line| {
            let text = String::from_utf8_lossy(&line);
            if !text.contains(word) {
                return None;
            }
            let rec = parse_line(text.trim_end()).ok()?;
            let Entry::Hook(h) = rec.entry else {
                return None;
            };
            (!h.subagent && wanted(&h.kind)).then_some(rec.ts)
        })
        .last()
}

fn last_prompt_at(log: &Path) -> Option<OffsetDateTime> {
    last_main_at(log, "UserPromptSubmit", |kind| {
        matches!(kind, HookKind::UserPrompt { .. })
    })
}

fn worked_again(card: &Card, dirs: &Dirs, s: &SessionRecord) -> bool {
    let Some(since) = card.meta["settled_at"][s.id.as_str()].as_str() else {
        return false;
    };
    let later = |at: OffsetDateTime| format_ts(at).as_str() > since;
    if card.result.as_ref().is_none_or(|r| r.tree.is_some()) || !s.last_event_at.is_some_and(later)
    {
        return false;
    }
    let log = dirs.events_dir().join(format!("{}.jsonl", s.id));
    last_main_at(&log, "Stop", |kind| matches!(kind, HookKind::Stop)).is_some_and(later)
}

#[derive(Default)]
struct Gathered {
    facts: BTreeMap<String, ResultFacts>,
    texts: BTreeMap<String, Card>,
}

fn unsettled(
    log: &CardLog,
    dirs: &Dirs,
    s: &SessionRecord,
    running: &BTreeSet<String>,
) -> Vec<(String, bool)> {
    log.open()
        .filter(|c| is_result(c) && names(c, &s.id))
        .filter_map(|c| {
            let sessions = &c.result.as_ref()?.facts.sessions;
            let settled = listed(c, "settled").contains(&s.id.as_str());
            let again = settled
                && !sessions.iter().any(|id| running.contains(id))
                && worked_again(c, dirs, s);
            (!settled || again).then(|| (c.id.clone(), again))
        })
        .collect()
}

fn gather(
    index: &Index,
    dirs: &Dirs,
    log: &CardLog,
    ended: &[SessionRecord],
    running: &BTreeSet<String>,
) -> Result<Gathered> {
    let mut gathered = Gathered::default();
    for s in ended {
        let open = unsettled(log, dirs, s, running);
        if open.is_empty() || ghost(dirs, s) {
            continue;
        }
        let mut wanted = vec![s];
        for (id, again) in open {
            if !again {
                continue;
            }
            let card = log.find(&id)?;
            let settled = listed(card, "settled");
            wanted.extend(ended.iter().filter(|o| settled.contains(&o.id.as_str())));
            if card.meta["handed"] != true {
                gathered.texts.entry(s.id.clone()).or_insert_with(|| {
                    let result =
                        extract_from_log(&dirs.events_dir().join(format!("{}.jsonl", s.id)));
                    automatic_card(index, s, result.as_ref())
                });
            }
        }
        for one in wanted {
            gathered
                .facts
                .entry(one.id.clone())
                .or_insert_with(|| session_facts(index, dirs, one));
        }
    }
    Ok(gathered)
}

fn resettle(
    index: &Index,
    card: &mut Card,
    s: &SessionRecord,
    ended: &[SessionRecord],
    gathered: &Gathered,
) -> bool {
    let text = (card.meta["handed"] != true).then(|| gathered.texts.get(&s.id));
    if matches!(text, Some(None)) {
        return false;
    }
    let others: Option<Vec<&SessionRecord>> = listed(card, "settled")
        .into_iter()
        .filter(|id| *id != s.id)
        .map(|id| ended.iter().find(|other| other.id == id))
        .collect();
    let all = others.map(|mut all| {
        all.push(s);
        all.into_iter()
            .map(|one| Some((one, gathered.facts.get(&one.id)?)))
            .collect::<Option<Vec<_>>>()
    });
    if matches!(all, Some(None)) {
        return false;
    }
    if let Some(Some(new)) = text {
        join(card, new.clone());
    }
    let Some(all) = all.flatten() else {
        if let Some(at) = s.last_event_at {
            card.meta["settled_at"][s.id.as_str()] = json!(format_ts(at));
        }
        return true;
    };
    let Some(record) = &mut card.result else {
        return false;
    };
    record.facts = ResultFacts {
        tickets: std::mem::take(&mut record.facts.tickets),
        sessions: std::mem::take(&mut record.facts.sessions),
        ..ResultFacts::default()
    };
    let mut marks = card.meta["settled_at"].clone();
    card.meta["settled"] = json!([]);
    for (one, facts) in all {
        settle(index, card, one, facts);
    }
    marks[s.id.as_str()] = card.meta["settled_at"][s.id.as_str()].clone();
    card.meta["settled_at"] = marks;
    true
}

fn covered(log: &CardLog, dirs: &Dirs, session: &str) -> bool {
    let named: Vec<&Card> = log
        .cards
        .iter()
        .filter(|c| is_result(c) && names(c, session))
        .collect();
    if named.is_empty() {
        return false;
    }
    if named.iter().any(|c| c.resolved.is_none()) {
        return true;
    }
    let prompt = last_prompt_at(&dirs.events_dir().join(format!("{session}.jsonl")));
    named
        .iter()
        .filter_map(|c| c.resolved.as_ref())
        .any(|r| prompt.is_none_or(|at| r.at >= at))
}

fn automatic_card(index: &Index, s: &SessionRecord, result: Option<&ResultText>) -> Card {
    let mut card = result_card(s, result, &facts_for(index, s));
    let first_line = result.and_then(|r| r.text.lines().map(str::trim).find(|l| !l.is_empty()));
    let headline = first_line.map_or_else(
        || "Session finished".to_owned(),
        |line| line.chars().take(HEADLINE_CHARS).collect(),
    );
    card.result = Some(ResultRecord {
        content: Content {
            headline,
            ..Content::default()
        },
        parts: Vec::new(),
        facts: ResultFacts {
            tickets: s.binding.id().map(str::to_owned).into_iter().collect(),
            sessions: vec![s.id.clone()],
            ..ResultFacts::default()
        },
        tree: None,
    });
    card.meta["handed"] = json!(false);
    card.meta["text_session"] = json!(s.id);
    card
}

fn join(card: &mut Card, new: Card) {
    let handed = card.meta["handed"] == true;
    let (Some(record), Some(newer)) = (&mut card.result, new.result) else {
        return;
    };
    for id in &newer.facts.tickets {
        push_new(&mut record.facts.tickets, id);
    }
    if handed || new.meta["has_text"] != true {
        if let Some(last) = record.facts.sessions.last()
            && card.meta["text_session"].is_null()
        {
            card.meta["text_session"] = json!(last);
        }
        return;
    }
    record.content.headline = newer.content.headline;
    record.content.outcome = newer.content.outcome;
    card.title = new.title;
    card.body_md = new.body_md;
    for key in [
        "binding",
        "facts",
        "has_text",
        "source",
        "truncated",
        "ended",
        "exit_code",
        "text_session",
    ] {
        card.meta[key] = new.meta[key].clone();
    }
    let attach = has_option(card, "attach") || new.options.iter().any(|o| o.key == "attach");
    card.options = options(attach);
}

fn ghost(dirs: &Dirs, s: &SessionRecord) -> bool {
    SessionId::parse(&s.id).is_ok_and(|id| is_ghost(dirs, &id))
}

pub fn raise(index: &Index, dirs: &Dirs, now: OffsetDateTime) -> Result<Vec<Card>> {
    let (mut ended, unended): (Vec<SessionRecord>, Vec<SessionRecord>) = index
        .sessions()?
        .into_iter()
        .partition(|s| s.state == SessionState::Ended);
    let running: BTreeSet<String> = unended.iter().map(|s| s.id.clone()).collect();
    if ended.is_empty() {
        return Ok(Vec::new());
    }
    ended.sort_by(|a, b| a.id.cmp(&b.id));
    let prefs = TicketPrefs::load(dirs);
    let settings = Settings::load_from(dirs).unwrap_or_default();
    let changed: BTreeSet<&str> = ended
        .iter()
        .filter(|s| {
            settings.result_cards
                && s.binding.id().is_none()
                && s.events > 0
                && now - ended_at(s) <= RAISE_WINDOW
                && !ghost(dirs, s)
        })
        .filter(|s| {
            matches!(
                files_fact(index, &s.id),
                FilesFact::Changed { files: 1.., .. }
            )
        })
        .map(|s| s.id.as_str())
        .collect();
    let store = CardStore::new(dirs.cards_file());
    let gathered = gather(index, dirs, &store.load()?, &ended, &running)?;
    let _lock = decide::lock(&store)?;
    let mut log = store.load()?;
    for s in &ended {
        let open = unsettled(&log, dirs, s, &running);
        if open.is_empty() || ghost(dirs, s) {
            continue;
        }
        let Some(one) = gathered.facts.get(&s.id) else {
            continue;
        };
        let paid = log.cards.iter().any(|c| {
            is_result(c)
                && names(c, &s.id)
                && !listed(c, "shared_sessions").contains(&s.id.as_str())
                && (c.is_open() || listed(c, "settled").contains(&s.id.as_str()))
        });
        for (i, (id, again)) in open.into_iter().enumerate() {
            let mut card = log.find(&id)?.clone();
            if i == 0 && !paid {
                let mut shared = listed(&card, "shared_sessions");
                shared.retain(|other| *other != s.id);
                card.meta["shared_sessions"] = json!(shared);
            }
            if !again {
                settle(index, &mut card, s, one);
            } else if !resettle(index, &mut card, s, &ended, &gathered) {
                continue;
            }
            page_pictures(index, dirs, s, &mut card);
            store.append_result(&card)?;
            log = store.load()?;
        }
    }

    let mut created = Vec::new();
    for s in &ended {
        if s.events == 0
            || now - ended_at(s) > RAISE_WINDOW
            || covered(&log, dirs, &s.id)
            || !enabled(index, &prefs, &settings, &s.binding)
            || ghost(dirs, s)
        {
            continue;
        }
        if s.binding.id().is_none() && !changed.contains(s.id.as_str()) {
            continue;
        }
        let result = extract_from_log(&dirs.events_dir().join(format!("{}.jsonl", s.id)));
        let new = automatic_card(index, s, result.as_ref());
        let found = target(&log, &s.workspace, new.ticket.as_deref(), &s.id).cloned();
        let existing = found.is_some();
        let mut card = match found {
            Some(mut card) => {
                join(&mut card, new);
                card
            }
            None => new,
        };
        settle(index, &mut card, s, &session_facts(index, dirs, s));
        page_pictures(index, dirs, s, &mut card);
        if existing {
            store.append_result(&card)?;
        } else {
            store.append_created(&card)?;
        }
        log = store.load()?;
        if !existing {
            created.push(log.find(&card.id)?.clone());
        }
    }
    Ok(created)
}
