//! Usage of agent Sessions. What Claude Code reports (plan and spend limits, its cost estimate;
//! see [`limits`]) comes first; tokens are read from its transcripts (the
//! `transcript_path` of the hook payloads). Every assistant line carries `message.usage`; its four
//! token counts are summed, deduplicated by message (a streamed message is written several times).
//! Sub-agents write to `<transcript without .jsonl>/subagents/*.jsonl`; those count for the same
//! Session. Transcripts are read incrementally by byte offset and kept as small samples in
//! `<data>/usage.json` (docs/FORMATS.md, "Usage file"), so startup does not re-read them.
//!
//! Totals are for today (UTC), the current 5-hour window (it starts at the first message after
//! the previous window ended) and the last 7 days. Kiln does not ask for the user's plan.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::attention::SessionAttention;
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::session::{SessionId, account_of};
use crate::settings::{Settings, write_atomic};

mod limits;
pub use limits::{Cost, Limit, Limits, ModelCost, PromptCache, SessionStatus, SpendAmount};

/// Current `usage.json` format version. 2 keeps usage by account; 1 is all the first's.
pub const USAGE_VERSION: u64 = 2;
/// Length of the rolling usage window.
pub const WINDOW_HOURS: i64 = 5;
/// How far back samples are kept.
pub const WEEK_DAYS: i64 = 7;
/// The model of a message or cost that names none.
pub const UNKNOWN_MODEL: &str = "unknown";

/// A model ID as usage is grouped: without a context suffix (`[1m]`) or a date suffix
/// (`-20251001`), so that the transcripts and the statusline name one model alike. `None` when
/// missing or `<synthetic>`.
pub(crate) fn model_id(raw: Option<&str>) -> Option<String> {
    let id = raw?.split('[').next()?.trim();
    let id = match id.rsplit_once('-') {
        Some((base, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => id,
    };
    (!id.is_empty() && id != "<synthetic>" && id != UNKNOWN_MODEL).then(|| id.to_owned())
}

/// The four counts of a message's `usage`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_creation: u64,
    pub cache_read: u64,
}

impl Tokens {
    pub fn total(&self) -> u64 {
        self.input_all() + self.output
    }

    /// Everything that went in: input, cache write and cache read.
    pub fn input_all(&self) -> u64 {
        self.input + self.cache_creation + self.cache_read
    }

    /// Cache reads as a share (0 to 1) of [`Self::input_all`]; `None` without input.
    pub fn efficiency(&self) -> Option<f64> {
        // Display only.
        #[allow(clippy::cast_precision_loss)]
        let share = |all: u64| self.cache_read as f64 / all as f64;
        Some(self.input_all()).filter(|all| *all > 0).map(share)
    }

    pub(crate) fn add(&mut self, o: &Self) {
        self.input += o.input;
        self.output += o.output;
        self.cache_creation += o.cache_creation;
        self.cache_read += o.cache_read;
    }

    /// Field-wise maximum: a streamed message's later lines only ever grow.
    pub(crate) fn max(&mut self, o: &Self) {
        self.input = self.input.max(o.input);
        self.output = self.output.max(o.output);
        self.cache_creation = self.cache_creation.max(o.cache_creation);
        self.cache_read = self.cache_read.max(o.cache_read);
    }
}

/// `999`, `1.5k`, `12k`, `1.3M`, `450M`: a token count in a few characters.
pub fn format_tokens(n: u64) -> String {
    fn trim(x: f64, decimals: bool) -> String {
        let text = if decimals {
            format!("{x:.1}")
        } else {
            format!("{x:.0}")
        };
        text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
    }
    // Lossless for any realistic count; this is display only.
    #[allow(clippy::cast_precision_loss)]
    let f = n as f64;
    if n < 1000 {
        n.to_string()
    } else if f < 999_500.0 {
        format!("{}k", trim(f / 1000.0, f < 9_950.0))
    } else if f < 999_500_000.0 {
        format!("{}M", trim(f / 1_000_000.0, f < 9_950_000.0))
    } else {
        format!("{}G", trim(f / 1_000_000_000.0, f < 9_950_000_000.0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sample {
    /// Unix seconds.
    ts: i64,
    tokens: Tokens,
    /// `message.id` and `requestId` joined; samples without one are never merged.
    key: Option<String>,
    /// `message.model`; `None` is [`UNKNOWN_MODEL`].
    model: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Transcript {
    session: String,
    offset: u64,
    samples: Vec<Sample>,
}

/// What one usage line of a transcript says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageLine {
    /// Unix seconds.
    pub ts: i64,
    pub tokens: Tokens,
    /// The dedupe key.
    pub key: Option<String>,
    pub model: Option<String>,
}

/// Reads one usage line of a transcript.
pub fn parse_transcript_line(line: &str) -> Option<UsageLine> {
    let v: Value = serde_json::from_str(line).ok()?;
    let message = v.get("message")?;
    let role = message
        .get("role")
        .and_then(Value::as_str)
        .or_else(|| v.get("type").and_then(Value::as_str));
    if role != Some("assistant") {
        return None;
    }
    let usage = message.get("usage")?.as_object()?;
    let count = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
    let tokens = Tokens {
        input: count("input_tokens"),
        output: count("output_tokens"),
        cache_creation: count("cache_creation_input_tokens"),
        cache_read: count("cache_read_input_tokens"),
    };
    let ts = v
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())?
        .unix_timestamp();
    let part = |o: &Value, k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
    let key = match (part(message, "id"), part(&v, "requestId")) {
        (None, None) => None,
        (a, b) => Some(format!(
            "{}|{}",
            a.unwrap_or_default(),
            b.unwrap_or_default()
        )),
    };
    Some(UsageLine {
        ts,
        tokens,
        key,
        model: model_id(message.get("model").and_then(Value::as_str)),
    })
}

/// The transcripts of the sub-agents of `transcript`'s conversation.
pub(crate) fn subagent_transcripts(transcript: &Path) -> Vec<PathBuf> {
    let dir = transcript.with_extension("").join("subagents");
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect()
}

impl Transcript {
    /// Folds complete `lines` in. Returns whether any sample changed.
    fn ingest(&mut self, text: &str) -> bool {
        let mut by_key: HashMap<String, usize> = self
            .samples
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((s.key.clone()?, i)))
            .collect();
        let mut changed = false;
        for line in text.lines() {
            let Some(UsageLine {
                ts,
                tokens,
                key,
                model,
            }) = parse_transcript_line(line)
            else {
                continue;
            };
            match key.as_ref().and_then(|k| by_key.get(k)).copied() {
                Some(i) => {
                    let mut merged = self.samples[i].tokens;
                    merged.max(&tokens);
                    if merged != self.samples[i].tokens {
                        self.samples[i].tokens = merged;
                        changed = true;
                    }
                    if self.samples[i].model.is_none() && model.is_some() {
                        self.samples[i].model = model;
                        changed = true;
                    }
                }
                None => {
                    if let Some(k) = &key {
                        by_key.insert(k.clone(), self.samples.len());
                    }
                    self.samples.push(Sample {
                        ts,
                        tokens,
                        key,
                        model,
                    });
                    changed = true;
                }
            }
        }
        changed
    }
}

/// Today, the current window and the last 7 days.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Periods {
    pub today: Tokens,
    pub window: Tokens,
    pub week: Tokens,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUsage {
    pub session: String,
    pub periods: Periods,
    /// By model ID; they add up to `periods`.
    pub models: BTreeMap<String, Periods>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageReport {
    pub now: OffsetDateTime,
    /// Start and end of the current 5-hour window; `None` when the last message is older.
    pub window: Option<(OffsetDateTime, OffsetDateTime)>,
    pub total: Periods,
    /// Tokens by model ID; they add up to `total`.
    pub models: BTreeMap<String, Periods>,
    /// Claude Code's cost estimate by model ID. Approximate: it reports cost per session, so
    /// each increase counts for the model of that statusline reading (sub-agents included).
    pub model_costs: BTreeMap<String, ModelCost>,
    /// Sessions with usage in the last 7 days, by Session ID.
    pub sessions: Vec<SessionUsage>,
    /// The plan or spend limits Claude Code reported that have not reset.
    pub limits: Limits,
    pub cost: Cost,
    pub spend_amount: Option<SpendAmount>,
    /// The latest statusline reading of each Session, by Session ID.
    pub statuses: BTreeMap<String, SessionStatus>,
    /// The same report for each account on its own (`None` is the first). Empty inside them.
    /// The limits above are the first account's; everything else there is the total.
    pub accounts: BTreeMap<Option<String>, UsageReport>,
}

/// "~$3.10": micro-dollars, to the cent.
pub fn format_cost(micros: u64) -> String {
    let cents = (micros + 5_000) / 10_000;
    format!("~${}.{:02}", cents / 100, cents % 100)
}

impl UsageReport {
    /// One account's report: empty when nothing is known of it, and this one when the report
    /// is not split by account.
    pub fn of(&self, account: Option<&str>) -> Cow<'_, Self> {
        if self.accounts.is_empty() {
            return Cow::Borrowed(self);
        }
        match self.accounts.get(&account.map(str::to_owned)) {
            Some(report) => Cow::Borrowed(report),
            None => Cow::Owned(Self {
                now: self.now,
                ..Self::default()
            }),
        }
    }

    /// Whether both reports hold the same data, ignoring when each was made: `now` is stamped
    /// on the report and on every account's report, and differs on every read.
    pub fn same_data(&self, other: &Self) -> bool {
        self.unstamped() == other.unstamped()
    }

    fn unstamped(&self) -> Self {
        let mut report = self.clone();
        report.now = OffsetDateTime::UNIX_EPOCH;
        report.accounts = report
            .accounts
            .iter()
            .map(|(account, r)| (account.clone(), r.unstamped()))
            .collect();
        report
    }

    /// Whether there is anything to show.
    pub fn has_content(&self) -> bool {
        self.limits != Limits::default() || self.total.week.total() > 0 || self.cost.week > 0
    }

    /// The one line the Ticker and `kiln usage` show: the reported percentages ("5h 23% · 7d
    /// 41%"), else tokens and estimated cost for today and 7 days.
    pub fn compact(&self) -> String {
        let reported: Vec<String> = [
            ("5h", self.limits.five_hour),
            ("7d", self.limits.seven_day),
            ("spend", self.limits.spend),
        ]
        .iter()
        .filter_map(|(name, l)| Some(format!("{name} {}%", (*l)?.used_percentage)))
        .collect();
        if !reported.is_empty() {
            return reported.join(" \u{b7} ");
        }
        let part = |name: &str, tokens: &Tokens, cost: u64| {
            let mut text = format!("{name} {}", format_tokens(tokens.total()));
            if self.cost.week > 0 {
                text.push(' ');
                text.push_str(&format_cost(cost));
            }
            text
        };
        let mut text = format!(
            "{} \u{b7} {}",
            part("today", &self.total.today, self.cost.today),
            part("7d", &self.total.week, self.cost.week)
        );
        if self.cost.week > 0 {
            text.push_str(" est.");
        }
        text
    }
}

impl Default for UsageReport {
    fn default() -> Self {
        Self {
            now: OffsetDateTime::UNIX_EPOCH,
            window: None,
            total: Periods::default(),
            models: BTreeMap::new(),
            model_costs: BTreeMap::new(),
            sessions: Vec::new(),
            limits: Limits::default(),
            cost: Cost::default(),
            spend_amount: None,
            statuses: BTreeMap::new(),
            accounts: BTreeMap::new(),
        }
    }
}

/// Start of the window that `now` falls in (or the last one that began), from sample times.
fn window_of(mut times: Vec<i64>, now: i64) -> Option<(i64, i64)> {
    times.sort_unstable();
    let len = WINDOW_HOURS * 3600;
    let mut start: Option<i64> = None;
    for t in times.into_iter().filter(|t| *t <= now) {
        if start.is_none_or(|s| t >= s + len) {
            start = Some(t);
        }
    }
    start.filter(|s| now < s + len).map(|s| (s, s + len))
}

/// Every transcript read so far.
#[derive(Debug, Clone, Default)]
pub struct UsageStore {
    transcripts: BTreeMap<String, Transcript>,
    reported: limits::Reported,
    /// The account of each Session seen, by Session ID; empty is the first.
    accounts: BTreeMap<String, String>,
    /// Where Session logs are, to learn a Session's account; without it every new one counts
    /// for the first.
    dirs: Option<Dirs>,
}

/// The account of `session` (empty is the first), from its record the first time it is seen.
fn learn(accounts: &mut BTreeMap<String, String>, dirs: Option<&Dirs>, session: &str) -> String {
    if let Some(account) = accounts.get(session) {
        return account.clone();
    }
    let Some((dirs, id)) = dirs.zip(SessionId::parse(session).ok()) else {
        return String::new();
    };
    // No log yet: ask again later.
    if !dirs.events_dir().join(format!("{id}.jsonl")).is_file() {
        return String::new();
    }
    let account = account_of(dirs, &id).unwrap_or_default();
    accounts.insert(session.to_owned(), account.clone());
    account
}

impl UsageStore {
    /// The store of `dirs`' `usage.json`, which finds each Session's account in its record.
    pub fn open(dirs: &Dirs) -> Self {
        let mut store = Self::load(&dirs.usage_file());
        store.dirs = Some(dirs.clone());
        store
    }

    /// Reads `usage.json`. A missing, unreadable or other-version file is empty (transcripts are
    /// read again from the start when their Sessions are seen).
    ///
    /// At `let mut without_model = Vec::new();`: Written before the model was kept.
    pub fn load(path: &Path) -> Self {
        let parsed = fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(|v| {
                let version = v.get("v").and_then(Value::as_u64);
                version.is_some_and(|v| (1..=USAGE_VERSION).contains(&v))
            });
        let mut store = Self::default();
        if let Some(doc) = &parsed {
            store.reported = limits::Reported::load(doc);
            let sessions = doc.get("sessions").and_then(Value::as_object);
            store.accounts = sessions
                .into_iter()
                .flatten()
                .filter_map(|(s, a)| Some((s.clone(), a.as_str()?.to_owned())))
                .collect();
        }
        let Some(map) = parsed
            .as_ref()
            .and_then(|v| v.get("transcripts"))
            .and_then(Value::as_object)
        else {
            return store;
        };
        let mut without_model = Vec::new();
        for (path, t) in map {
            let rows = t.get("samples").and_then(Value::as_array);
            if rows.is_some_and(|rows| {
                rows.iter()
                    .any(|r| r.as_array().is_some_and(|r| r.len() < 7))
            }) {
                without_model.push(path);
            }
            let n = |v: &Value| v.as_u64().unwrap_or(0);
            let samples = t
                .get("samples")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|r| {
                            let r = r.as_array()?;
                            Some(Sample {
                                ts: r.first()?.as_i64()?,
                                tokens: Tokens {
                                    input: n(r.get(1)?),
                                    output: n(r.get(2)?),
                                    cache_creation: n(r.get(3)?),
                                    cache_read: n(r.get(4)?),
                                },
                                key: r.get(5).and_then(Value::as_str).map(str::to_owned),
                                model: model_id(r.get(6).and_then(Value::as_str)),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            store.transcripts.insert(
                path.clone(),
                Transcript {
                    session: t
                        .get("session")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    offset: t.get("offset").and_then(Value::as_u64).unwrap_or(0),
                    samples,
                },
            );
        }
        for path in without_model {
            store.read_again(path);
        }
        store
    }

    /// Reads a transcript from the start, to learn its models. Keeps what is cached when the
    /// file is gone or unreadable.
    fn read_again(&mut self, path: &str) {
        if !Path::new(path).is_file() {
            return;
        }
        let Some(old) = self.transcripts.remove(path) else {
            return;
        };
        if self.refresh(&old.session, Path::new(path)).is_err() {
            self.transcripts.insert(path.to_owned(), old);
        }
    }

    /// Writes `usage.json` atomically.
    pub fn save(&self, path: &Path) -> Result<()> {
        let transcripts: serde_json::Map<String, Value> = self
            .transcripts
            .iter()
            .map(|(p, t)| {
                let rows: Vec<Value> = t
                    .samples
                    .iter()
                    .map(|s| {
                        json!([
                            s.ts,
                            s.tokens.input,
                            s.tokens.output,
                            s.tokens.cache_creation,
                            s.tokens.cache_read,
                            s.key,
                            s.model
                        ])
                    })
                    .collect();
                (
                    p.clone(),
                    json!({"session": t.session, "offset": t.offset, "samples": rows}),
                )
            })
            .collect();
        let (limits, account_limits, costs) = self.reported.save();
        let used: HashSet<&str> = self
            .transcripts
            .values()
            .filter(|t| !t.samples.is_empty())
            .map(|t| t.session.as_str())
            .collect();
        let sessions: BTreeMap<&String, &String> = self
            .accounts
            .iter()
            .filter(|(s, _)| used.contains(s.as_str()))
            .collect();
        let doc = json!({
            "v": USAGE_VERSION, "transcripts": transcripts, "limits": limits,
            "account_limits": account_limits, "costs": costs, "sessions": sessions,
        });
        let text = serde_json::to_string(&doc).map_err(|e| Error::Session(e.to_string()))?;
        write_atomic(path, text.as_bytes())
    }

    /// Reads what was appended to `transcript` (Session `session`'s) and to its sub-agents'
    /// transcripts since the last call. A missing file is not an error. Returns whether any
    /// sample changed.
    ///
    /// At `changed |= self.refresh_file(session, …`: One unreadable sub-agent file must not hide
    /// the others.
    pub fn refresh(&mut self, session: &str, transcript: &Path) -> Result<bool> {
        learn(&mut self.accounts, self.dirs.as_ref(), session);
        let mut changed = self.refresh_file(session, transcript)?;
        for path in subagent_transcripts(transcript) {
            changed |= self.refresh_file(session, &path).unwrap_or(false);
        }
        Ok(changed)
    }

    /// At `let mut changed = t.session.as_str() < session;`: Session IDs sort by start time: the
    /// newest of those naming a transcript keeps it.
    ///
    /// At `let Some(end) = bytes.iter().rposition(|b| *b == …`: Only whole lines: an unfinished
    /// last line waits for the next read.
    fn refresh_file(&mut self, session: &str, transcript: &Path) -> Result<bool> {
        let Ok(meta) = fs::metadata(transcript) else {
            return Ok(false);
        };
        let key = transcript.to_string_lossy().into_owned();
        let t = self.transcripts.entry(key).or_default();
        let mut changed = t.session.as_str() < session;
        if changed {
            t.session = session.to_owned();
        }
        if meta.len() < t.offset {
            t.samples.clear();
            t.offset = 0;
            changed = true;
        }
        if meta.len() == t.offset {
            return Ok(changed);
        }
        let mut file = fs::File::open(transcript).map_err(|e| Error::io("open", transcript, e))?;
        file.seek(SeekFrom::Start(t.offset))
            .map_err(|e| Error::io("seek", transcript, e))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|e| Error::io("read", transcript, e))?;
        let Some(end) = bytes.iter().rposition(|b| *b == b'\n').map(|i| i + 1) else {
            return Ok(changed);
        };
        let text = String::from_utf8_lossy(&bytes[..end]);
        changed |= t.ingest(&text);
        t.offset += end as u64;
        Ok(changed)
    }

    /// Reads the transcript of every Session in `states` that names one. A transcript named by
    /// several counts for the newest Session.
    pub fn refresh_all(&mut self, states: &HashMap<String, SessionAttention>) -> bool {
        let mut changed = false;
        for (session, s) in states {
            if let Some(t) = &s.transcript {
                changed |= self.refresh(session, Path::new(t)).unwrap_or(false);
            }
        }
        changed
    }

    /// Reads the statusline snapshots in `dir` ([`crate::Dirs::statusline_dir`]). Returns
    /// whether anything changed.
    pub fn refresh_reported(&mut self, dir: &Path, now: OffsetDateTime) -> bool {
        let (accounts, dirs) = (&mut self.accounts, self.dirs.as_ref());
        self.reported
            .refresh(dir, now, &mut |session| learn(accounts, dirs, session))
    }

    /// Drops samples older than [`WEEK_DAYS`] and transcripts that are gone and empty.
    pub fn prune(&mut self, now: OffsetDateTime) {
        let cut = (now - Duration::days(WEEK_DAYS)).unix_timestamp();
        for t in self.transcripts.values_mut() {
            t.samples.retain(|s| s.ts >= cut);
        }
        self.transcripts
            .retain(|p, t| !t.samples.is_empty() || Path::new(p).exists());
        self.reported.prune(now);
        let events = self.dirs.as_ref().map(Dirs::events_dir);
        self.accounts.retain(|session, _| {
            self.reported.sessions.contains_key(session)
                || self.transcripts.values().any(|t| t.session == *session)
                || events
                    .as_ref()
                    .is_some_and(|dir| dir.join(format!("{session}.jsonl")).is_file())
        });
    }

    /// Totals and per-Session totals as of `now`.
    ///
    /// At `let mut seen: HashMap<(&str, &str), usize> = …`: A Session can hold a message twice: a
    /// sub-agent's file may repeat its parent's.
    ///
    /// At `kept.1 = kept.1.min(s.ts);`: Not by the order of the map the files are kept in.
    pub fn report(&self, now: OffsetDateTime) -> UsageReport {
        let known = self.known_accounts();
        let counts = |a: &str| known.as_ref().is_none_or(|k| a.is_empty() || k.contains(a));
        let accounts: BTreeSet<&str> = self
            .transcripts
            .values()
            .map(|t| self.account(&t.session))
            .chain(self.reported.accounts())
            .chain(self.reported.sessions.keys().map(|s| self.account(s)))
            .chain([""])
            .filter(|a| counts(a))
            .collect();
        let mut report = self.part(now, None, &counts);
        report.accounts = accounts
            .into_iter()
            .map(|a| {
                let key = (!a.is_empty()).then(|| a.to_owned());
                (key, self.part(now, Some(a), &|other| other == a))
            })
            .collect();
        report
    }

    fn known_accounts(&self) -> Option<BTreeSet<String>> {
        let path = self.dirs.as_ref()?.settings_file();
        if !path.is_file() {
            return None;
        }
        let settings = Settings::load(&path).ok()?;
        Some(settings.accounts.into_iter().map(|a| a.id).collect())
    }

    /// The account a Session is known to run in; empty is the first.
    fn account(&self, session: &str) -> &str {
        self.accounts.get(session).map_or("", String::as_str)
    }

    /// The report of `only` one account, or of all with the first account's limits.
    fn part(
        &self,
        now: OffsetDateTime,
        only: Option<&str>,
        counts: &dyn Fn(&str) -> bool,
    ) -> UsageReport {
        let now_ts = now.unix_timestamp();
        let week_from = now_ts - WEEK_DAYS * 86_400;
        let today_from = now_ts - now_ts.rem_euclid(86_400);
        let mine: Vec<&Transcript> = self
            .transcripts
            .values()
            .filter(|t| counts(self.account(&t.session)))
            .collect();
        let times: Vec<i64> = mine
            .iter()
            .flat_map(|t| t.samples.iter().map(|s| s.ts))
            .filter(|t| *t >= week_from)
            .collect();
        let window = window_of(times, now_ts);
        let mut seen: HashMap<(&str, &str), usize> = HashMap::new();
        let mut samples: Vec<(&str, i64, Tokens, Option<&str>)> = Vec::new();
        for t in mine {
            for s in &t.samples {
                let model = s.model.as_deref();
                if let Some(key) = &s.key {
                    match seen.entry((&t.session, key)) {
                        Entry::Occupied(at) => {
                            let kept = &mut samples[*at.get()];
                            kept.1 = kept.1.min(s.ts);
                            kept.2.max(&s.tokens);
                            kept.3 = kept.3.or(model);
                            continue;
                        }
                        Entry::Vacant(at) => {
                            at.insert(samples.len());
                        }
                    }
                }
                samples.push((&t.session, s.ts, s.tokens, model));
            }
        }
        let place = |p: &mut Periods, ts: i64, tokens: &Tokens| {
            p.week.add(tokens);
            if ts >= today_from {
                p.today.add(tokens);
            }
            if window.is_some_and(|(a, b)| ts >= a && ts < b) {
                p.window.add(tokens);
            }
        };
        let mut total = Periods::default();
        let mut models: BTreeMap<String, Periods> = BTreeMap::new();
        let mut per: BTreeMap<&str, (Periods, BTreeMap<String, Periods>)> = BTreeMap::new();
        for (session, ts, tokens, model) in samples {
            if ts < week_from || ts > now_ts || tokens.total() == 0 {
                continue;
            }
            let model = model.unwrap_or(UNKNOWN_MODEL);
            let (mine, my_models) = per.entry(session).or_default();
            place(&mut total, ts, &tokens);
            place(mine, ts, &tokens);
            place(models.entry(model.to_owned()).or_default(), ts, &tokens);
            place(my_models.entry(model.to_owned()).or_default(), ts, &tokens);
        }
        let ts =
            |x: i64| OffsetDateTime::from_unix_timestamp(x).unwrap_or(OffsetDateTime::UNIX_EPOCH);
        UsageReport {
            now,
            window: window.map(|(a, b)| (ts(a), ts(b))),
            total,
            models,
            model_costs: self.reported.model_costs(now_ts, window, counts),
            sessions: per
                .into_iter()
                .filter(|(s, _)| !s.is_empty())
                .map(|(s, (periods, models))| SessionUsage {
                    session: s.to_owned(),
                    periods,
                    models,
                })
                .collect(),
            limits: self.reported.limits(now_ts, only.unwrap_or_default()),
            cost: self.reported.cost(now_ts, counts),
            spend_amount: self.reported.spend_amount(now_ts, only.unwrap_or_default()),
            statuses: self
                .reported
                .sessions
                .iter()
                .filter(|(s, _)| only.is_none_or(|a| self.account(s) == a))
                .map(|(s, status)| (s.clone(), status.clone()))
                .collect(),
            accounts: BTreeMap::new(),
        }
    }
}

#[cfg(test)]
mod tests;
