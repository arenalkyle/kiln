//! Retro records, `.kiln/retro/<session id>.json` (ADR-0024; docs/FORMATS.md, "Retro record"),
//! which Sessions wait to be read, and the reading of them one at a time.
//!
//! Everything here reads files and [`Retro::run`] and [`Retro::read`] wait for `claude`: keep it
//! off the UI thread.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File, TryLockError};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use time::{Duration, OffsetDateTime};

use super::outside;
use super::score::{self, Finding, Input, Window};
use super::{Facts, TokenCounts};
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::events::{Entry, Record, format_ts, read_from};
use crate::session::{SessionId, SessionRecord, SessionState};
use crate::settings::{Settings, write_atomic};
use crate::ticket_usage::UsageCounter;
use crate::workspace::Workspace;

/// The `v` of a retro record.
pub const RECORD_VERSION: u64 = 1;
/// Over this share of the 5-hour limit, in percent, no waiting Session is read.
pub const LIMIT_PERCENT: u32 = 80;
/// Most entries of each list of facts that a record keeps.
const KEPT: usize = 100;

/// What the retro itself used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spent {
    pub calls: u64,
    pub tokens: TokenCounts,
    pub cost_micros: u64,
}

impl Spent {
    pub fn add(&mut self, other: &Spent) {
        self.calls += other.calls;
        add_tokens(&mut self.tokens, &other.tokens);
        self.cost_micros += other.cost_micros;
    }
}

/// One Session that was read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetroRecord {
    pub v: u64,
    pub session: String,
    /// The binding when read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default)]
    pub ghost: bool,
    /// When it was read, RFC 3339.
    pub read: String,
    /// All tokens the Session had used by then, by its usage record.
    pub used: u64,
    /// `None` when the answer was thrown away.
    pub difficulty: Option<f64>,
    /// What the usage went on.
    pub summary: Option<String>,
    #[serde(default)]
    pub findings: Vec<Finding>,
    pub facts: Facts,
    /// Under "Retro": what reading this Session cost, over all reads.
    #[serde(rename = "Retro", default)]
    pub spent: Spent,
    /// Keys this build does not know.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Records added up, for a Ticket and its sub-Tickets.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Total {
    pub sessions: usize,
    pub tokens: TokenCounts,
    /// In millionths of a dollar, of the models with a price.
    pub cost_micros: Option<u64>,
    /// The mean of the scored Sessions, weighted by the tokens they used.
    pub difficulty: Option<f64>,
    pub findings: Vec<Finding>,
    #[serde(rename = "Retro")]
    pub spent: Spent,
}

fn add_tokens(to: &mut TokenCounts, t: &TokenCounts) {
    to.input = to.input.saturating_add(t.input);
    to.cache_write = to.cache_write.saturating_add(t.cache_write);
    to.cache_read = to.cache_read.saturating_add(t.cache_read);
    to.output = to.output.saturating_add(t.output);
}

/// Adds up records; no model is asked.
pub fn add_up<'a>(records: impl IntoIterator<Item = &'a RetroRecord>) -> Total {
    let mut total = Total::default();
    let (mut weighted, mut weight) = (0.0, 0.0);
    for r in records {
        total.sessions += 1;
        for row in &r.facts.usage {
            add_tokens(&mut total.tokens, &row.tokens);
            if let Some(cost) = row.cost_micros {
                *total.cost_micros.get_or_insert(0) += cost;
            }
        }
        if let Some(d) = r.difficulty {
            #[allow(clippy::cast_precision_loss)]
            let w = r.used.max(1) as f64;
            weighted += d * w;
            weight += w;
        }
        total.findings.extend(r.findings.iter().cloned());
        total.spent.add(&r.spent);
    }
    total.difficulty = (weight > 0.0).then(|| (weighted / weight * 10.0).round() / 10.0);
    total
}

fn folder(ws: &Workspace) -> PathBuf {
    ws.root().join(".kiln").join("retro")
}

fn path(ws: &Workspace, session: &str) -> PathBuf {
    folder(ws).join(format!("{session}.json"))
}

pub(super) enum Stored {
    Absent,
    /// Does not parse, or another `v`: left alone.
    Broken,
    Found(Box<RetroRecord>),
}

pub(super) fn stored(ws: &Workspace, session: &str) -> Stored {
    let text = match fs::read_to_string(path(ws, session)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stored::Absent,
        Err(_) => return Stored::Broken,
    };
    match serde_json::from_str::<RetroRecord>(&text) {
        Ok(r) if r.v == RECORD_VERSION && r.session == session => Stored::Found(Box::new(r)),
        _ => Stored::Broken,
    }
}

/// The record of one Session, when there is one this build reads.
pub fn record(ws: &Workspace, session: &str) -> Option<RetroRecord> {
    match stored(ws, session) {
        Stored::Found(r) => Some(*r),
        Stored::Absent | Stored::Broken => None,
    }
}

/// Every record of the Workspace, by Session ID. Sync conflict copies are left out.
pub fn records(ws: &Workspace) -> Vec<RetroRecord> {
    let mut out: Vec<RetroRecord> = fs::read_dir(folder(ws))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            record(ws, file.strip_suffix(".json")?)
        })
        .collect();
    out.sort_by(|a, b| a.session.cmp(&b.session));
    out
}

pub(super) fn save(ws: &Workspace, record: &RetroRecord) -> Result<()> {
    let dir = folder(ws);
    fs::create_dir_all(&dir).map_err(|e| Error::io("create", &dir, e))?;
    let text = serde_json::to_string_pretty(record).map_err(|e| Error::Serialize {
        what: "retro record",
        message: e.to_string(),
    })?;
    write_atomic(&path(ws, &record.session), text.as_bytes())
}

/// Records whose reading failed in this process: how often, and when they are tried again.
static FAILED: Mutex<BTreeMap<PathBuf, (u32, OffsetDateTime)>> = Mutex::new(BTreeMap::new());

/// Whether a failed reading still waits, so that it does not block the Sessions behind it.
pub(super) fn held_back(ws: &Workspace, session: &str, now: OffsetDateTime) -> bool {
    let failed = FAILED.lock().unwrap_or_else(PoisonError::into_inner);
    failed
        .get(&path(ws, session))
        .is_some_and(|(_, again)| now < *again)
}

/// Doubles the wait with each failure: 10 minutes first, a day at most.
pub(super) fn failed(ws: &Workspace, session: &str, now: OffsetDateTime) {
    let mut failed = FAILED.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = failed.entry(path(ws, session)).or_insert((0, now));
    entry.0 += 1;
    let minutes = (5_i64 << entry.0.min(9)).min(24 * 60);
    entry.1 = now + Duration::minutes(minutes);
}

/// Adds what a later call cost to the record of the first of `sessions` that has one.
pub(super) fn spent<'a>(
    ws: &Workspace,
    sessions: impl Iterator<Item = &'a str>,
    cost: &Spent,
) -> Result<()> {
    for session in sessions {
        if let Some(mut record) = record(ws, session) {
            record.spent.add(cost);
            return save(ws, &record);
        }
    }
    Ok(())
}

/// Whether a Session is to be read: it has ended and used more than `min_tokens` (a Ghost's
/// whatever it used), and was not read before or has doubled since (`before` is what it had used).
pub fn due(ended: bool, ghost: bool, used: u64, min_tokens: u64, before: Option<u64>) -> bool {
    ended
        && match before {
            Some(before) => used > 0 && used >= before.saturating_mul(2),
            None => ghost || used > min_tokens,
        }
}

/// Whether the Session is a Ghost's: its log carries the mark.
fn is_ghost(dirs: &Dirs, session: &SessionRecord) -> bool {
    SessionId::parse(&session.id).is_ok_and(|id| crate::session::is_ghost(dirs, &id))
}

/// The Session a record is made of.
pub(super) struct Of {
    pub id: String,
    pub ticket: Option<String>,
    pub ghost: bool,
    pub account: Option<String>,
    pub used: u64,
}

/// Whether a retro reads now, in this Kiln or another process of this computer.
pub fn running(dirs: &Dirs) -> bool {
    let file = File::open(dirs.data_dir().join("retro.lock"));
    file.is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock)))
}

/// What [`Retro::run`] did.
#[derive(Debug, Clone, Default)]
pub struct Run {
    pub read: Vec<RetroRecord>,
    /// How many are still waiting.
    pub waiting: usize,
    /// Why it stopped before the last one.
    pub stopped: Option<String>,
}

pub(super) struct Log {
    records: Vec<Record>,
    pub(super) transcripts: BTreeSet<String>,
}

/// The retro of one Workspace over its Sessions on this computer.
pub struct Retro<'a> {
    pub(super) ws: &'a Workspace,
    pub(super) dirs: &'a Dirs,
    pub(super) settings: &'a Settings,
    /// Every Session of the Workspace: which part of a shared conversation is whose depends on
    /// all of them.
    pub(super) sessions: &'a [SessionRecord],
    usage: UsageCounter,
    logs: HashMap<String, Log>,
}

impl<'a> Retro<'a> {
    pub fn new(
        ws: &'a Workspace,
        dirs: &'a Dirs,
        settings: &'a Settings,
        sessions: &'a [SessionRecord],
    ) -> Self {
        Self {
            ws,
            dirs,
            settings,
            sessions,
            usage: UsageCounter::default(),
            logs: HashMap::new(),
        }
    }

    pub(super) fn log(&mut self, id: &str) -> &Log {
        let dirs = self.dirs;
        self.logs.entry(id.to_owned()).or_insert_with(|| {
            let path = dirs.events_dir().join(format!("{id}.jsonl"));
            let records = read_from(&path, 0).map_or_else(|_| Vec::new(), |tail| tail.records);
            let transcripts = records
                .iter()
                .filter_map(|r| match &r.entry {
                    Entry::Hook(h) if !h.subagent => {
                        h.raw.get("transcript_path").and_then(Value::as_str)
                    }
                    _ => None,
                })
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect();
            Log {
                records,
                transcripts,
            }
        })
    }

    fn used(&mut self, id: &str) -> Option<u64> {
        let models = self
            .usage
            .session_total(self.ws, self.dirs, self.sessions, id)?;
        Some(models.values().map(|t| t.total()).sum())
    }

    /// The ended Sessions that wait to be read, the one that ended first in front. Whether the
    /// retro is on is not asked here.
    pub fn waiting(&mut self) -> Vec<String> {
        let mut ended: Vec<&SessionRecord> = self
            .sessions
            .iter()
            .filter(|s| s.state == SessionState::Ended)
            .collect();
        ended.sort_by_key(|s| (s.ended_at, s.id.as_str()));
        let mut out = Vec::new();
        for s in ended {
            let before = match stored(self.ws, &s.id) {
                Stored::Broken => continue,
                Stored::Absent => None,
                Stored::Found(r) => Some(r.used),
            };
            if self.log(&s.id).transcripts.is_empty() {
                continue;
            }
            let before = before.or_else(|| {
                let ws = self.ws;
                outside::read_before(ws, &self.log(&s.id).transcripts).map(|r| r.used)
            });
            let Some(used) = self.used(&s.id) else {
                continue;
            };
            let min = self.settings.retro.min_tokens;
            let there = self
                .log(&s.id)
                .transcripts
                .iter()
                .any(|t| PathBuf::from(t).is_file());
            if there && due(true, is_ghost(self.dirs, s), used, min, before) {
                out.push(s.id.clone());
            }
        }
        out
    }

    /// The facts and excerpts of one Session. Calls nothing.
    pub fn input(&mut self, id: &str) -> Result<Input> {
        let sessions = self.sessions;
        let mine = sessions.iter().find(|s| s.id == id);
        let transcripts = self.log(id).transcripts.clone();
        let mut windows = HashMap::new();
        if let Some(mine) = mine {
            for transcript in &transcripts {
                let others: Vec<OffsetDateTime> = sessions
                    .iter()
                    .filter(|s| s.id != id && self.log(&s.id).transcripts.contains(transcript))
                    .map(|s| s.started_at)
                    .collect();
                if !others.is_empty() {
                    let window = Window {
                        from: mine.started_at,
                        to: others.into_iter().filter(|t| *t > mine.started_at).min(),
                    };
                    windows.insert(transcript.clone(), window);
                }
            }
        }
        score::gather(&transcripts, &windows, &self.log(id).records)
            .ok_or_else(|| Error::Session(format!("retro: no transcript of Session {id} is here")))
    }

    pub(super) fn on(&self) -> Result<()> {
        if self.settings.retro.on {
            Ok(())
        } else {
            Err(Error::Session(
                "retro: it is off; set `on = true` under [retro] in Settings".into(),
            ))
        }
    }

    /// One retro reads at a time on this computer; the lock ends with the returned file.
    pub(super) fn lock(&self) -> Result<File> {
        let dir = self.dirs.data_dir();
        fs::create_dir_all(dir).map_err(|e| Error::io("create", dir, e))?;
        let path = dir.join("retro.lock");
        let file = File::create(&path).map_err(|e| Error::io("create", &path, e))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => {
                Err(Error::Session("retro: another one is running".into()))
            }
            Err(TryLockError::Error(e)) => Err(Error::io("lock", &path, e)),
        }
    }

    fn read_locked(&mut self, id: &str, now: OffsetDateTime) -> Result<RetroRecord> {
        let session = self
            .sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| Error::SessionNotFound(id.to_owned()))?;
        if session.state != SessionState::Ended {
            return Err(Error::Session(format!("retro: Session {id} has not ended")));
        }
        let before = match stored(self.ws, id) {
            Stored::Broken => {
                return Err(Error::Session(format!(
                    "retro: the record of Session {id} cannot be read and is left alone"
                )));
            }
            Stored::Absent => None,
            Stored::Found(r) => Some(*r),
        };
        let used = self.used(id).unwrap_or(0);
        let input = self.input(id)?;
        let transcripts = self.log(id).transcripts.clone();
        let outside = outside::read_before(self.ws, &transcripts);
        let of = Of {
            id: id.to_owned(),
            ticket: session.binding.id().map(str::to_owned),
            ghost: is_ghost(self.dirs, session),
            account: session.account.clone(),
            used,
        };
        let before = match (before, outside.clone()) {
            (Some(mut mine), Some(theirs)) => {
                mine.spent.add(&theirs.spent);
                Some(mine)
            }
            (mine, theirs) => mine.or(theirs),
        };
        let record = self.keep(of, &input, before, None, now)?;
        if outside.is_some() {
            outside::forget(self.ws, &transcripts)?;
        }
        Ok(record)
    }

    /// Asks the model about `input` and writes the record. `outside` is what a record of a
    /// Session outside Kiln says of it, saved with the record so it is never without.
    pub(super) fn keep(
        &self,
        of: Of,
        input: &Input,
        before: Option<RetroRecord>,
        outside: Option<serde_json::Value>,
        now: OffsetDateTime,
    ) -> Result<RetroRecord> {
        let reply = score::ask(self.settings, self.dirs, of.account.as_deref(), input)?;
        let mut spent = before.as_ref().map(|r| r.spent).unwrap_or_default();
        spent.add(&Spent {
            calls: 1,
            tokens: reply.tokens,
            cost_micros: reply.cost_micros,
        });
        let mut facts = input.facts.clone();
        facts.commands.truncate(KEPT);
        facts.repeats.truncate(KEPT);
        facts.repairs.truncate(KEPT);
        facts.reads.truncate(KEPT);
        facts.rewrites.truncate(KEPT);
        facts.subagents.truncate(KEPT);
        let answer = reply.answer;
        let mut extra = before.map(|r| r.extra).unwrap_or_default();
        extra.remove(outside::KEY);
        extra.extend(outside.map(|o| (outside::KEY.to_owned(), o)));
        let record = RetroRecord {
            v: RECORD_VERSION,
            session: of.id,
            ticket: of.ticket,
            ghost: of.ghost,
            read: format_ts(now),
            used: of.used,
            difficulty: answer.as_ref().map(|a| a.difficulty),
            summary: answer.as_ref().map(|a| a.usage.clone()),
            findings: answer.map(|a| a.findings).unwrap_or_default(),
            facts,
            spent,
            extra,
        };
        save(self.ws, &record)?;
        Ok(record)
    }

    /// Reads one ended Session the user asked for: the switch is not asked.
    pub fn read_asked(&mut self, id: &str, now: OffsetDateTime) -> Result<RetroRecord> {
        let _lock = self.lock()?;
        self.read_locked(id, now)
    }

    /// Reads one ended Session now, whatever it used and however full the limit is.
    pub fn read(&mut self, id: &str, now: OffsetDateTime) -> Result<RetroRecord> {
        self.on()?;
        let _lock = self.lock()?;
        self.read_locked(id, now)
    }

    /// Reads the waiting Sessions one at a time, until the 5-hour limit is over
    /// [`LIMIT_PERCENT`] or a call fails. `full` says what the limit is at, in percent.
    pub fn run(
        &mut self,
        now: impl Fn() -> OffsetDateTime,
        full: impl Fn() -> Option<u32>,
    ) -> Result<Run> {
        self.run_while(now, full, || true)
    }

    /// [`Retro::run`], ending before the next call once `on` says no.
    pub fn run_while(
        &mut self,
        now: impl Fn() -> OffsetDateTime,
        full: impl Fn() -> Option<u32>,
        on: impl Fn() -> bool,
    ) -> Result<Run> {
        self.on()?;
        let _lock = self.lock()?;
        let waiting = self.waiting();
        let mut run = Run {
            waiting: waiting.len(),
            ..Run::default()
        };
        for id in waiting {
            if !on() {
                break;
            }
            if let Some(percent) = full().filter(|p| *p > LIMIT_PERCENT) {
                run.stopped = Some(format!("the 5-hour limit is at {percent}%"));
                break;
            }
            // A removed account holds back its own Session only, not the ones behind it.
            let account = self
                .sessions
                .iter()
                .find(|s| s.id == id)
                .and_then(|s| s.account.as_deref());
            let usable = crate::accounts::serving(self.settings, account)
                .and_then(|id| score::further_account(self.settings, id.as_deref()).map(drop));
            if let Err(e) = usable {
                run.stopped = Some(e.to_string());
                continue;
            }
            if held_back(self.ws, &id, now()) {
                continue;
            }
            match self.read_locked(&id, now()) {
                Ok(record) => run.read.push(record),
                Err(e) => {
                    failed(self.ws, &id, now());
                    run.stopped = Some(e.to_string());
                    break;
                }
            }
            run.waiting -= 1;
        }
        Ok(run)
    }
}
