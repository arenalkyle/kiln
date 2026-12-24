//! Lasting token usage per Session and Ticket (ADR-0018; docs/FORMATS.md, "Usage record").
//! Everything here reads files: call it off the UI thread.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::Dirs;
use crate::error::{Error, Result};
use crate::events::{Entry, format_ts, read_from};
use crate::session::{SessionRecord, SessionState};
use crate::settings::write_atomic;
use crate::usage::{Tokens, UNKNOWN_MODEL, parse_transcript_line, subagent_transcripts};
use crate::workspace::Workspace;

/// The `v` of a usage record.
pub const RECORD_VERSION: u64 = 1;
/// A running Session's record is written at most this often (and when Kiln quits).
const WRITE_EVERY: Duration = Duration::minutes(5);
/// How long after a Session ended its transcripts are still watched for late lines.
const LATE_LINES: Duration = Duration::minutes(5);

/// Tokens by model ID ([`UNKNOWN_MODEL`] when a message named none).
pub type ModelTokens = BTreeMap<String, Tokens>;

fn sum(models: &ModelTokens) -> Tokens {
    let mut total = Tokens::default();
    models.values().for_each(|t| total.add(t));
    total
}

/// What a Ticket's Sessions used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketTotal {
    pub models: ModelTokens,
    /// Claude Sessions of the Ticket, those without a record included.
    pub sessions: usize,
    /// How many of [`Self::sessions`] nothing is known about.
    pub unrecorded: usize,
}

impl TicketTotal {
    pub fn total(&self) -> Tokens {
        sum(&self.models)
    }

    fn add(&mut self, counted: Option<&ModelTokens>) {
        self.sessions += 1;
        match counted {
            Some(models) => {
                for (model, t) in models {
                    self.models.entry(model.clone()).or_default().add(t);
                }
            }
            None => self.unrecorded += 1,
        }
    }
}

struct Record {
    ticket: Option<String>,
    updated: Option<OffsetDateTime>,
    models: ModelTokens,
    /// The whole object, so that unknown keys are kept.
    doc: Map<String, Value>,
}

enum Stored {
    Absent,
    /// Does not parse, or another `v`: left alone.
    Broken,
    Found(Record),
}

fn record_path(ws: &Workspace, session: &str) -> PathBuf {
    ws.usage_dir().join(format!("{session}.json"))
}

fn read_record(path: &Path) -> Stored {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stored::Absent,
        Err(_) => return Stored::Broken,
    };
    let Ok(Value::Object(doc)) = serde_json::from_str(&text) else {
        return Stored::Broken;
    };
    if doc.get("v").and_then(Value::as_u64) != Some(RECORD_VERSION) {
        return Stored::Broken;
    }
    let Some(rows) = doc.get("models").and_then(Value::as_object) else {
        return Stored::Broken;
    };
    let models = rows
        .iter()
        .map(|(model, row)| {
            let n = |k: &str| row.get(k).and_then(Value::as_u64).unwrap_or(0);
            let tokens = Tokens {
                input: n("input"),
                output: n("output"),
                cache_creation: n("cache_write"),
                cache_read: n("cache_read"),
            };
            (model.clone(), tokens)
        })
        .collect();
    let text = |k: &str| doc.get(k).and_then(Value::as_str);
    Stored::Found(Record {
        ticket: text("ticket").map(str::to_owned),
        updated: text("updated").and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok()),
        models,
        doc,
    })
}

/// The larger of each count: what was counted once stays.
fn merge(into: &mut ModelTokens, other: &ModelTokens) {
    for (model, t) in other {
        into.entry(model.clone()).or_default().max(t);
    }
}

/// Writes the record of a Ghost's Session with about how many tokens each stage used
/// (ADR-0021), under `stages`.
pub(crate) fn record_stages(
    ws: &Workspace,
    session: &str,
    ticket: &str,
    models: &ModelTokens,
    stages: &BTreeMap<String, u64>,
) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    write_record(ws, session, Some(ticket), Some(models), now)?;
    let path = record_path(ws, session);
    let Stored::Found(mut record) = read_record(&path) else {
        return Ok(());
    };
    record.doc.insert("stages".into(), json!(stages));
    let text = Value::Object(record.doc).to_string();
    crate::settings::write_atomic(&path, text.as_bytes())
}

/// Writes `session`'s record. `counted` is `None` when no transcript could be read: an existing
/// record then keeps its counts and only takes the new ticket, and none is made.
fn write_record(
    ws: &Workspace,
    session: &str,
    ticket: Option<&str>,
    counted: Option<&ModelTokens>,
    now: OffsetDateTime,
) -> Result<()> {
    let path = record_path(ws, session);
    let (mut doc, mut models) = match read_record(&path) {
        Stored::Broken => return Ok(()),
        Stored::Found(r) => (r.doc, r.models),
        Stored::Absent if counted.is_none() => return Ok(()),
        Stored::Absent => (Map::new(), ModelTokens::new()),
    };
    if let Some(counted) = counted {
        merge(&mut models, counted);
    }
    doc.insert("v".into(), json!(RECORD_VERSION));
    doc.insert("session".into(), json!(session));
    match ticket {
        Some(t) => doc.insert("ticket".into(), json!(t)),
        None => doc.remove("ticket"),
    };
    doc.insert("updated".into(), json!(format_ts(now)));
    let mut rows = match doc.remove("models") {
        Some(Value::Object(rows)) => rows,
        _ => Map::new(),
    };
    for (model, t) in &models {
        let row = rows.entry(model.clone()).or_insert_with(|| json!({}));
        if !row.is_object() {
            *row = json!({});
        }
        row["input"] = json!(t.input);
        row["output"] = json!(t.output);
        row["cache_write"] = json!(t.cache_creation);
        row["cache_read"] = json!(t.cache_read);
    }
    doc.insert("models".into(), Value::Object(rows));
    let text = serde_json::to_string_pretty(&doc).map_err(|e| Error::Session(e.to_string()))?;
    let dir = ws.usage_dir();
    fs::create_dir_all(&dir).map_err(|e| Error::io("create", &dir, e))?;
    write_atomic(&path, format!("{text}\n").as_bytes())
}

/// The transcripts a Session's event log has named so far.
#[derive(Default)]
struct Names {
    offset: u64,
    transcripts: BTreeSet<String>,
}

#[derive(Clone)]
struct Message {
    /// Unix seconds.
    ts: i64,
    tokens: Tokens,
    model: Option<String>,
}

impl Message {
    fn merge(&mut self, other: &Self) {
        self.tokens.max(&other.tokens);
        if self.model.is_none() {
            self.model.clone_from(&other.model);
        }
    }
}

/// One transcript file as read so far.
#[derive(Default)]
struct File {
    offset: u64,
    keyed: HashMap<String, Message>,
    keyless: Vec<Message>,
}

impl File {
    /// Reads the whole lines appended since the last call. A shorter file is read again from the
    /// start; messages already counted stay.
    fn read(&mut self, path: &Path, len: u64) -> std::io::Result<()> {
        if len < self.offset {
            self.offset = 0;
            self.keyless.clear();
        }
        if len == self.offset {
            return Ok(());
        }
        let mut file = fs::File::open(path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let Some(end) = bytes.iter().rposition(|b| *b == b'\n').map(|i| i + 1) else {
            return Ok(());
        };
        for line in String::from_utf8_lossy(&bytes[..end]).lines() {
            let Some(l) = parse_transcript_line(line) else {
                continue;
            };
            let message = Message {
                ts: l.ts,
                tokens: l.tokens,
                model: l.model,
            };
            match l.key {
                Some(key) => {
                    self.keyed
                        .entry(key)
                        .and_modify(|m| m.merge(&message))
                        .or_insert(message);
                }
                None => self.keyless.push(message),
            }
        }
        self.offset += end as u64;
        Ok(())
    }
}

/// Counts Sessions' tokens from their transcripts, by offset, and keeps the records up to date.
/// `sessions` is always every Session of the Workspace: which Session a message belongs to
/// depends on all of them.
#[derive(Default)]
pub struct UsageCounter {
    logs: HashMap<String, Names>,
    files: HashMap<PathBuf, File>,
    /// Running Sessions and when this process last wrote their record.
    running: HashMap<String, Option<OffsetDateTime>>,
    /// Ended Sessions that need nothing more, with the ticket they were settled for.
    settled: HashMap<String, Option<String>>,
}

impl UsageCounter {
    fn read_logs(&mut self, dirs: &Dirs, sessions: &[SessionRecord]) {
        for s in sessions {
            let log = dirs.events_dir().join(format!("{}.jsonl", s.id));
            let names = self.logs.entry(s.id.clone()).or_default();
            let len = fs::metadata(&log).map_or(0, |m| m.len());
            if len < names.offset {
                *names = Names::default();
            }
            if len == names.offset {
                continue;
            }
            let Ok(tail) = read_from(&log, names.offset) else {
                continue;
            };
            for rec in tail.records {
                if let Entry::Hook(h) = rec.entry
                    && !h.subagent
                    && let Some(path) = h.raw.get("transcript_path").and_then(Value::as_str)
                    && !path.is_empty()
                {
                    names.transcripts.insert(path.to_owned());
                }
            }
            names.offset = tail.next_offset;
        }
    }

    fn is_claude(&self, session: &str) -> bool {
        self.logs
            .get(session)
            .is_some_and(|n| !n.transcripts.is_empty())
    }

    /// Whether a transcript of `session` was written after `time`.
    fn written_since(&self, session: &str, time: OffsetDateTime) -> bool {
        self.logs.get(session).is_some_and(|names| {
            names.transcripts.iter().any(|t| {
                let main = PathBuf::from(t);
                let mut paths = subagent_transcripts(&main);
                paths.push(main);
                paths.iter().any(|p| {
                    fs::metadata(p)
                        .and_then(|m| m.modified())
                        .is_ok_and(|m| OffsetDateTime::from(m) > time)
                })
            })
        })
    }

    /// The tokens of `session`'s messages, or `None` when none of its transcripts was ever
    /// read. A message belongs to the newest Session that names its transcript and had started
    /// by its time.
    ///
    /// At `let namers: Vec<(i64, &str)> = sessions`: Start and ID of every Session naming this
    /// transcript.
    ///
    /// At `let folder = main.with_extension("");`: Sub-agent files already read stay counted when
    /// their folder is gone.
    ///
    /// At `read_any |= file.read(&path, meta.len()).is_ok();`: One unreadable file must not hide
    /// the others.
    fn count(&mut self, session: &str, sessions: &[SessionRecord]) -> Option<ModelTokens> {
        let mut read_any = false;
        let mut messages: HashMap<String, Message> = HashMap::new();
        let mut keyless = Vec::new();
        for transcript in &self.logs.get(session)?.transcripts {
            let namers: Vec<(i64, &str)> = sessions
                .iter()
                .filter(|s| {
                    self.logs
                        .get(&s.id)
                        .is_some_and(|n| n.transcripts.contains(transcript))
                })
                .map(|s| (s.started_at.unix_timestamp(), s.id.as_str()))
                .collect();
            let mine = |ts: i64| {
                namers
                    .iter()
                    .filter(|(start, _)| *start <= ts)
                    .max()
                    .is_some_and(|(_, id)| *id == session)
            };
            let main = PathBuf::from(transcript);
            let mut paths = subagent_transcripts(&main);
            let folder = main.with_extension("");
            paths.extend(
                self.files
                    .keys()
                    .filter(|p| p.starts_with(&folder) && !paths.contains(p))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            paths.push(main);
            for path in paths {
                match fs::metadata(&path) {
                    Ok(meta) => {
                        let file = self.files.entry(path.clone()).or_default();
                        read_any |= file.read(&path, meta.len()).is_ok();
                    }
                    Err(_) => read_any |= self.files.contains_key(&path),
                }
                let Some(file) = self.files.get(&path) else {
                    continue;
                };
                for (key, m) in file.keyed.iter().filter(|(_, m)| mine(m.ts)) {
                    messages
                        .entry(key.clone())
                        .and_modify(|have| have.merge(m))
                        .or_insert_with(|| m.clone());
                }
                keyless.extend(file.keyless.iter().filter(|m| mine(m.ts)).cloned());
            }
        }
        read_any.then(|| {
            let mut models = ModelTokens::new();
            for m in messages.into_values().chain(keyless) {
                let model = m.model.unwrap_or_else(|| UNKNOWN_MODEL.to_owned());
                models.entry(model).or_default().add(&m.tokens);
            }
            models
        })
    }

    /// Writes the records that are due: a running Session of this process (`pid`) at most every
    /// 5 minutes, a Session that ended, one whose ticket changed, and, one per call, one that
    /// ended without an up-to-date record.
    ///
    /// At `if !self.running.contains_key(&s.id) && !moved`: One that was running in this process
    /// does not wait its turn.
    pub fn record_due(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        pid: u32,
        now: OffsetDateTime,
    ) {
        self.read_logs(dirs, sessions);
        let mut backfill_left = 1;
        for s in sessions {
            let ticket = s.binding.id().map(str::to_owned);
            let ended = s.state == SessionState::Ended;
            if !ended && s.pid.is_some_and(|p| p != pid) {
                continue;
            }
            let recent = s.ended_at.is_some_and(|at| now - at < LATE_LINES);
            if ended && !recent && self.settled.get(&s.id) == Some(&ticket) {
                continue;
            }
            if !self.is_claude(&s.id) {
                if ended {
                    self.settled.insert(s.id.clone(), ticket);
                }
                continue;
            }
            let stored = read_record(&record_path(ws, &s.id));
            let moved = matches!(&stored, Stored::Found(r) if r.ticket != ticket);
            if ended {
                let current = match &stored {
                    Stored::Broken => true,
                    Stored::Found(r) => {
                        !moved
                            && r.updated.zip(s.ended_at).is_none_or(|(u, e)| u >= e)
                            && !r.updated.is_some_and(|u| self.written_since(&s.id, u))
                    }
                    Stored::Absent => false,
                };
                if !current {
                    if !self.running.contains_key(&s.id) && !moved {
                        if backfill_left == 0 {
                            continue;
                        }
                        backfill_left -= 1;
                    }
                    let counted = self.count(&s.id, sessions);
                    if write_record(ws, &s.id, ticket.as_deref(), counted.as_ref(), now).is_err() {
                        continue;
                    }
                }
                self.running.remove(&s.id);
                self.settled.insert(s.id.clone(), ticket);
                self.forget_files(&s.id);
            } else {
                self.settled.remove(&s.id);
                let last = self.running.entry(s.id.clone()).or_default();
                if !moved && last.is_some_and(|at| now - at < WRITE_EVERY) {
                    continue;
                }
                let counted = self.count(&s.id, sessions);
                if counted.is_some()
                    && write_record(ws, &s.id, ticket.as_deref(), counted.as_ref(), now).is_ok()
                {
                    self.running.insert(s.id.clone(), Some(now));
                }
            }
        }
    }

    /// Writes the record of every running Session of this process now: Kiln is quitting.
    ///
    /// At `let _ = write_record(ws, &s.id, s.binding.id(), …`: A failed write is made up for at the
    /// next start.
    pub fn record_running(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        pid: u32,
        now: OffsetDateTime,
    ) {
        self.read_logs(dirs, sessions);
        for s in sessions {
            if s.state == SessionState::Ended || s.pid.is_some_and(|p| p != pid) {
                continue;
            }
            if let Some(counted) = self.count(&s.id, sessions) {
                let _ = write_record(ws, &s.id, s.binding.id(), Some(&counted), now);
            }
        }
    }

    /// Drops what was read for a settled Session, unless another Session shares it.
    fn forget_files(&mut self, session: &str) {
        let Some(mine) = self.logs.get(session) else {
            return;
        };
        let shared: HashSet<&String> = self
            .logs
            .iter()
            .filter(|(id, _)| self.running.contains_key(*id))
            .flat_map(|(_, n)| &n.transcripts)
            .collect();
        for t in mine.transcripts.iter().filter(|t| !shared.contains(t)) {
            let main = PathBuf::from(t);
            let folder = main.with_extension("");
            self.files
                .retain(|p, _| *p != main && !p.starts_with(&folder));
        }
    }

    /// A local Session's tokens: its record, and what its transcripts hold beyond it.
    fn known(
        &mut self,
        ws: &Workspace,
        s: &SessionRecord,
        sessions: &[SessionRecord],
    ) -> Option<ModelTokens> {
        let mut models = match read_record(&record_path(ws, &s.id)) {
            Stored::Broken => return None,
            Stored::Absent => return self.count(&s.id, sessions),
            Stored::Found(r) => {
                let done = s.state == SessionState::Ended
                    && r.updated
                        .zip(s.ended_at)
                        .is_some_and(|(u, e)| u >= e && !self.written_since(&s.id, u));
                if done {
                    return Some(r.models);
                }
                r.models
            }
        };
        if let Some(counted) = self.count(&s.id, sessions) {
            merge(&mut models, &counted);
        }
        Some(models)
    }

    /// The tokens of the Session `id`, or `None` when nothing is known. A Session of another
    /// computer has its record only.
    pub fn session_total(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        id: &str,
    ) -> Option<ModelTokens> {
        self.read_logs(dirs, sessions);
        match sessions.iter().find(|s| s.id == id) {
            Some(s) => self.known(ws, s, sessions),
            None => match read_record(&record_path(ws, id)) {
                Stored::Found(r) => Some(r.models),
                Stored::Absent | Stored::Broken => None,
            },
        }
    }

    /// What the Sessions bound to the Ticket `id` used. A binding in the event log wins over a
    /// record's.
    ///
    /// At `let local: HashSet<&str> = …`: Records from other computers, or of Sessions whose logs
    /// are gone.
    ///
    /// At `if other`: A sync conflict copy is named for no Session: it must not count again.
    pub fn ticket_total(
        &mut self,
        ws: &Workspace,
        dirs: &Dirs,
        sessions: &[SessionRecord],
        id: &str,
    ) -> TicketTotal {
        self.read_logs(dirs, sessions);
        let is_it = |t: Option<&str>| t.is_some_and(|t| t.eq_ignore_ascii_case(id));
        let mut total = TicketTotal::default();
        for s in sessions.iter().filter(|s| is_it(s.binding.id())) {
            if self.is_claude(&s.id) || record_path(ws, &s.id).exists() {
                let known = self.known(ws, s, sessions);
                total.add(known.as_ref());
            }
        }
        let local: HashSet<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
        for path in fs::read_dir(ws.usage_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
        {
            let stem = path.file_stem().and_then(|n| n.to_str());
            let other = path.extension().is_some_and(|x| x == "json")
                && stem.is_some_and(|n| !local.contains(n));
            if other
                && let Stored::Found(r) = read_record(&path)
                && r.doc.get("session").and_then(Value::as_str) == stem
                && is_it(r.ticket.as_deref())
            {
                total.add(Some(&r.models));
            }
        }
        total
    }
}

#[cfg(test)]
mod tests;
