//! Whether a change that should save tokens did (56.2): the marks in local app data
//! (`savings.toml`, docs/FORMATS.md) and the comparison of what finished Tickets and Sessions used
//! before and after each. Everything here reads files: call it off the UI thread.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::Dirs;
use crate::error::{Error, Result};
use crate::git::worktree::Worktrees;
use crate::index::{Index, ListQuery};
use crate::proposals::project_of;
use crate::retro::store::{self, RetroRecord};
use crate::retro::{PRICES_DATE, TokenCounts, list_cost_micros};
use crate::session::SessionRecord;
use crate::settings::{ExternalPrefix, Settings, write_atomic};
use crate::ticket::State;
use crate::ticket_usage::{ModelTokens, UsageCounter};
use crate::usage::{format_cost, format_tokens};
use crate::workspace::Workspace;

/// The `v` of the marks file.
pub const VERSION: u64 = 1;
/// Fewer than this many on either side says nothing.
pub const ENOUGH: usize = 5;
/// What stands in the place of figures when there are fewer than [`ENOUGH`].
pub const NOT_ENOUGH: &str = "not enough yet";
/// Said wherever figures are shown.
pub const HINT: &str = "The work differs, so this is a hint, not a measurement.";

/// One change that should save tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// RFC 3339.
    pub at: String,
    pub name: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    v: u64,
    /// The switches, models and Kit version as last seen, to tell a change from them.
    #[serde(default)]
    seen: BTreeMap<String, String>,
    #[serde(default)]
    savings: Vec<Mark>,
    /// Keys this build does not know.
    #[serde(flatten)]
    extra: toml::Table,
}

fn path(dirs: &Dirs) -> PathBuf {
    dirs.data_dir().join("savings.toml")
}

fn load(dirs: &Dirs) -> Result<File> {
    let path = path(dirs);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(File {
                v: VERSION,
                ..File::default()
            });
        }
        Err(e) => return Err(Error::io("read", &path, e)),
    };
    let failed = |message: String| Error::Serialize {
        what: "savings marks",
        message,
    };
    let file: File = toml::from_str(&text).map_err(|e| failed(e.to_string()))?;
    if file.v != VERSION {
        return Err(failed(format!("version {} is not known", file.v)));
    }
    Ok(file)
}

/// Reads, changes and writes the file under its lock. It is written only when `change` says so.
fn update<T>(dirs: &Dirs, change: impl FnOnce(&mut File) -> (T, bool)) -> Result<T> {
    let lock_path = dirs.data_dir().join("savings.lock");
    let lock = || -> std::io::Result<fs::File> {
        fs::create_dir_all(dirs.data_dir())?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)?;
        file.lock()?;
        Ok(file)
    };
    let _lock = lock().map_err(|e| Error::io("lock", &lock_path, e))?;
    let mut file = load(dirs)?;
    let (out, changed) = change(&mut file);
    if changed {
        let text = toml::to_string_pretty(&file).map_err(|e| Error::Serialize {
            what: "savings marks",
            message: e.to_string(),
        })?;
        write_atomic(&path(dirs), text.as_bytes())?;
    }
    Ok(out)
}

fn stamp(at: OffsetDateTime) -> String {
    at.replace_nanosecond(0)
        .unwrap_or(at)
        .format(&Rfc3339)
        .unwrap_or_default()
}

/// The marks, oldest first.
pub fn marks(dirs: &Dirs) -> Result<Vec<Mark>> {
    Ok(load(dirs)?.savings)
}

/// Sets a mark now.
pub fn mark(dirs: &Dirs, name: &str) -> Result<Mark> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(Error::Serialize {
            what: "savings mark",
            message: "a mark needs a name".into(),
        });
    }
    let mark = Mark {
        at: stamp(OffsetDateTime::now_utc()),
        name,
    };
    update(dirs, |file| {
        file.savings.push(mark.clone());
        (mark, true)
    })
}

fn watched(settings: &Settings, kit: &str) -> BTreeMap<String, String> {
    let m = &settings.models;
    let on = if settings.trim_output { "on" } else { "off" };
    [
        ("trim_output", on),
        ("models.search", &m.search),
        ("models.run", &m.run),
        ("models.build", &m.build),
        ("models.review", &m.review),
        ("models.hard", &m.hard),
        ("models.retro", &m.retro),
        ("kit", kit),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect()
}

fn observe_at(dirs: &Dirs, settings: &Settings, kit: &str, now: OffsetDateTime) -> Result<()> {
    let seen = watched(settings, kit);
    update(dirs, |file| {
        if file.seen == seen {
            return ((), false);
        }
        for (key, value) in &seen {
            // A bare package version is how `kit` was stored before it named the files.
            if let Some(old) = file
                .seen
                .get(key)
                .filter(|old| *old != value && !(key == "kit" && *old == "0.0.0"))
            {
                file.savings.push(Mark {
                    at: stamp(now),
                    name: format!("{key}: {old} -> {value}"),
                });
            }
        }
        file.seen.clone_from(&seen);
        ((), true)
    })
}

/// Sets a mark for each switch, model or Kit version that changed since the last call. The first
/// call only remembers them.
pub fn observe(dirs: &Dirs, settings: &Settings) -> Result<()> {
    observe_at(
        dirs,
        settings,
        &crate::kit::built_version(),
        OffsetDateTime::now_utc(),
    )
}

/// [`observe`] for a change of Settings, so that even the first one is marked.
pub fn observe_change(dirs: &Dirs, before: &Settings, after: &Settings) -> Result<()> {
    observe(dirs, before)?;
    observe(dirs, after)
}

/// The project of a folder; for one that was a removed Ghost worktree, of its repository.
fn project(dirs: &Dirs, cwd: &str) -> Option<String> {
    project_of(cwd).or_else(|| {
        let trees = Worktrees::new(dirs);
        let repo = trees.removed_repo(Path::new(cwd)).ok().flatten()?;
        project_of(&repo.to_string_lossy())
    })
}

/// Tokens and cost of one finished Ticket or Session, or their mean over several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Spend {
    pub output: u64,
    /// Context that was new: input and cache writes.
    pub stored: u64,
    /// Context read again from the cache.
    pub reread: u64,
    /// In millionths of a dollar; `None` when a model has no price.
    pub cost_micros: Option<u64>,
}

impl Default for Spend {
    fn default() -> Self {
        Self {
            output: 0,
            stored: 0,
            reread: 0,
            cost_micros: Some(0),
        }
    }
}

impl Spend {
    fn add_tokens(&mut self, t: &TokenCounts, cost: Option<u64>) {
        let stored = t.input.saturating_add(t.cache_write);
        if t.output == 0 && stored == 0 && t.cache_read == 0 {
            return;
        }
        self.add(&Spend {
            output: t.output,
            stored,
            reread: t.cache_read,
            cost_micros: cost,
        });
    }

    fn add(&mut self, o: &Spend) {
        self.output = self.output.saturating_add(o.output);
        self.stored = self.stored.saturating_add(o.stored);
        self.reread = self.reread.saturating_add(o.reread);
        self.cost_micros = self
            .cost_micros
            .zip(o.cost_micros)
            .map(|(a, b)| a.saturating_add(b));
    }

    fn total(&self) -> u64 {
        self.output
            .saturating_add(self.stored)
            .saturating_add(self.reread)
    }

    /// `12k out, 80k stored, 1.2M re-read, ~$0.40`.
    pub fn text(&self) -> String {
        let cost = self
            .cost_micros
            .map_or_else(|| "cost unknown".to_owned(), format_cost);
        format!(
            "{} out, {} stored, {} re-read, {cost}",
            format_tokens(self.output),
            format_tokens(self.stored),
            format_tokens(self.reread),
        )
    }
}

/// A finished Ticket or Session that can be compared.
#[derive(Debug, Clone)]
struct Item {
    project: String,
    /// The difficulty, as a whole number.
    difficulty: u8,
    start: OffsetDateTime,
    end: OffsetDateTime,
    spend: Spend,
}

/// What was finished on one side of a mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Side {
    pub count: usize,
    /// The mean of one; `None` with [`NOT_ENOUGH`] on either side.
    pub mean: Option<Spend>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Pair {
    pub before: Side,
    pub after: Side,
}

impl Pair {
    pub fn enough(&self) -> bool {
        self.before.count >= ENOUGH && self.after.count >= ENOUGH
    }
}

/// One project and difficulty: only within these is anything compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub project: String,
    pub difficulty: u8,
    pub tickets: Pair,
    pub sessions: Pair,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub at: String,
    pub name: String,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The date of the price table the costs are from.
    pub prices_date: &'static str,
    /// Newest mark first.
    pub changes: Vec<Change>,
}

type Sides = [Vec<Spend>; 2];

/// Work that was running at the mark is on neither side.
fn split(items: &[Item], at: OffsetDateTime) -> BTreeMap<(&str, u8), Sides> {
    let mut out: BTreeMap<(&str, u8), Sides> = BTreeMap::new();
    for item in items {
        let side = if item.end <= at {
            0
        } else if item.start >= at {
            1
        } else {
            continue;
        };
        out.entry((&item.project, item.difficulty)).or_default()[side].push(item.spend);
    }
    out
}

fn pair(sides: &Sides) -> Pair {
    let enough = sides.iter().all(|s| s.len() >= ENOUGH);
    let side = |spends: &[Spend]| {
        let mean = enough.then(|| {
            let mut sum = Spend::default();
            spends.iter().for_each(|s| sum.add(s));
            let n = spends.len() as u64;
            Spend {
                output: sum.output / n,
                stored: sum.stored / n,
                reread: sum.reread / n,
                cost_micros: sum.cost_micros.map(|c| c / n),
            }
        });
        Side {
            count: spends.len(),
            mean,
        }
    };
    Pair {
        before: side(&sides[0]),
        after: side(&sides[1]),
    }
}

fn compare(marks: &[Mark], tickets: &[Item], sessions: &[Item]) -> Vec<Change> {
    let mut out: Vec<(OffsetDateTime, Change)> = marks
        .iter()
        .filter_map(|m| {
            let at = OffsetDateTime::parse(&m.at, &Rfc3339).ok()?;
            let (t, s) = (split(tickets, at), split(sessions, at));
            let mut keys: Vec<(&str, u8)> = t.keys().chain(s.keys()).copied().collect();
            keys.sort_unstable();
            keys.dedup();
            let none = Sides::default();
            let groups = keys
                .into_iter()
                .map(|key| Group {
                    project: key.0.to_owned(),
                    difficulty: key.1,
                    tickets: pair(t.get(&key).unwrap_or(&none)),
                    sessions: pair(s.get(&key).unwrap_or(&none)),
                })
                .collect();
            let change = Change {
                at: m.at.clone(),
                name: m.name.clone(),
                groups,
            };
            Some((at, change))
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.0));
    out.into_iter().map(|(_, c)| c).collect()
}

/// What a Session used: by its retro record, which knows the cost best, plus at list price what
/// its usage record has counted beyond that since.
fn spend_of(record: Option<&RetroRecord>, counted: Option<&ModelTokens>) -> Option<Spend> {
    let read = record.map(|r| {
        let mut spend = Spend::default();
        for row in &r.facts.usage {
            spend.add_tokens(&row.tokens, row.cost_micros);
        }
        spend
    });
    let Some(models) = counted else { return read };
    let models = models.iter().map(|(model, t)| {
        let t = TokenCounts {
            input: t.input,
            cache_write: t.cache_creation,
            cache_read: t.cache_read,
            output: t.output,
        };
        (model, t)
    });
    let mut all = Spend::default();
    for (model, t) in models.clone() {
        all.add_tokens(&t, list_cost_micros(model, &t));
    }
    let (Some(record), Some(mut spend)) = (record, read) else {
        return Some(all);
    };
    if all.total() <= spend.total() {
        return Some(spend);
    }
    for (model, t) in models {
        let mut extra = t;
        for row in record.facts.usage.iter().filter(|row| row.model == *model) {
            let had = &row.tokens;
            extra.input = extra.input.saturating_sub(had.input);
            extra.cache_write = extra.cache_write.saturating_sub(had.cache_write);
            extra.cache_read = extra.cache_read.saturating_sub(had.cache_read);
            extra.output = extra.output.saturating_sub(had.output);
        }
        spend.add_tokens(&extra, list_cost_micros(model, &extra));
    }
    Some(spend)
}

/// The difficulty (61.2) of records together, as a whole number.
fn difficulty(records: &[&RetroRecord]) -> Option<u8> {
    let mean = store::add_up(records.iter().copied()).difficulty?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let whole = mean.round().clamp(0.0, 5.0) as u8;
    Some(whole)
}

struct Seen<'a> {
    session: &'a SessionRecord,
    record: Option<&'a RetroRecord>,
    project: Option<String>,
    spend: Option<Spend>,
}

fn session_item(seen: &Seen<'_>) -> Option<Item> {
    Some(Item {
        project: seen.project.clone()?,
        difficulty: difficulty(&[seen.record?])?,
        start: seen.session.started_at,
        end: seen.session.ended_at?,
        spend: seen.spend?,
    })
}

/// A Ticket is in the project that took most of its tokens. One with a running Session, or with a
/// Session that was asked something and has no figures, is left out. `elsewhere` are the records
/// of its Sessions on other computers.
fn ticket_item(sessions: &[&Seen<'_>], elsewhere: &[&RetroRecord]) -> Option<Item> {
    let mut spend = Spend::default();
    let mut projects: BTreeMap<&str, u64> = BTreeMap::new();
    let (mut start, mut end) = (None, None);
    for seen in sessions {
        let ended = seen.session.ended_at?;
        let began = seen.session.started_at;
        start = Some(start.map_or(began, |s: OffsetDateTime| s.min(began)));
        end = Some(end.map_or(ended, |e: OffsetDateTime| e.max(ended)));
        match &seen.spend {
            Some(s) => {
                spend.add(s);
                if let Some(project) = &seen.project {
                    *projects.entry(project).or_default() += s.total();
                }
            }
            None if seen.session.prompts > 0 => return None,
            None => {}
        }
    }
    for record in elsewhere {
        if let Some(s) = spend_of(Some(record), None) {
            spend.add(&s);
        }
        if let Ok(read) = OffsetDateTime::parse(&record.read, &Rfc3339) {
            start = Some(start.map_or(read, |s: OffsetDateTime| s.min(read)));
            end = Some(end.map_or(read, |e: OffsetDateTime| e.max(read)));
        }
    }
    let records: Vec<&RetroRecord> = sessions
        .iter()
        .filter_map(|s| s.record)
        .chain(elsewhere.iter().copied())
        .collect();
    Some(Item {
        project: (*projects.iter().max_by_key(|p| p.1)?.0).to_owned(),
        difficulty: difficulty(&records)?,
        start: start?,
        end: end?,
        spend,
    })
}

/// The comparison for every mark, from the Workspace's records and the Sessions this computer
/// knows.
pub fn report(
    ws: &Workspace,
    dirs: &Dirs,
    index: &mut Index,
    external_prefixes: &[ExternalPrefix],
) -> Result<Report> {
    let mut report = Report {
        prices_date: PRICES_DATE,
        changes: Vec::new(),
    };
    let marks = marks(dirs)?;
    if marks.is_empty() {
        return Ok(report);
    }
    index.sync()?;
    index.sync_sessions(dirs, external_prefixes)?;
    let sessions = index.sessions()?;
    let all_records = store::records(ws);
    let records: HashMap<&str, &RetroRecord> = all_records
        .iter()
        .map(|r| (r.session.as_str(), r))
        .collect();
    let here: HashSet<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
    let mut elsewhere: HashMap<&str, Vec<&RetroRecord>> = HashMap::new();
    for record in &all_records {
        if let Some(ticket) = &record.ticket
            && !here.contains(record.session.as_str())
        {
            elsewhere.entry(ticket).or_default().push(record);
        }
    }
    let done = index.list(&ListQuery {
        state: Some(State::Done),
        ..ListQuery::default()
    })?;
    let mut bound: BTreeMap<String, Vec<usize>> = done
        .iter()
        .map(|t| (t.id.to_string(), Vec::new()))
        .collect();
    let mut counter = UsageCounter::default();
    let mut projects: HashMap<&str, Option<String>> = HashMap::new();
    let mut seen = Vec::new();
    for session in &sessions {
        let record = records.get(session.id.as_str()).copied();
        let of = session.binding.id().and_then(|id| bound.get_mut(id));
        if record.is_none() && of.is_none() {
            continue;
        }
        if let Some(of) = of {
            of.push(seen.len());
        }
        let counted = counter.session_total(ws, dirs, &sessions, &session.id);
        let project = projects
            .entry(&session.cwd)
            .or_insert_with(|| self::project(dirs, &session.cwd))
            .clone();
        seen.push(Seen {
            session,
            record,
            project,
            spend: spend_of(record, counted.as_ref()),
        });
    }
    let session_items: Vec<Item> = seen.iter().filter_map(session_item).collect();
    let ticket_items: Vec<Item> = bound
        .iter()
        .filter_map(|(id, of)| {
            let sessions: Vec<&Seen<'_>> = of.iter().map(|i| &seen[*i]).collect();
            let other = elsewhere.get(id.as_str()).map_or(&[][..], Vec::as_slice);
            ticket_item(&sessions, other)
        })
        .collect();
    report.changes = compare(&marks, &ticket_items, &session_items);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retro::{Role, UsageRow};
    use time::Duration;

    fn at(hour: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::hours(hour)
    }

    fn item(start: i64, output: u64, cost: Option<u64>) -> Item {
        Item {
            project: "app".into(),
            difficulty: 2,
            start: at(start),
            end: at(start + 1),
            spend: Spend {
                output,
                stored: output * 2,
                reread: output * 10,
                cost_micros: cost,
            },
        }
    }

    fn marked(hour: i64) -> Vec<Mark> {
        vec![Mark {
            at: stamp(at(hour)),
            name: "change".into(),
        }]
    }

    #[test]
    fn means_before_and_after_a_mark() {
        let mut items: Vec<Item> = (0..5u32)
            .map(|i| item(i64::from(i) * 2, 100 + u64::from(i), Some(10)))
            .collect();
        items.extend((0..5).map(|i| item(100 + i * 2, 50, Some(4))));
        let got = compare(&marked(50), &items, &[]);
        let group = &got[0].groups[0];
        assert_eq!((group.project.as_str(), group.difficulty), ("app", 2));
        assert!(group.tickets.enough());
        assert_eq!(
            group.tickets.before.mean,
            Some(Spend {
                output: 102,
                stored: 204,
                reread: 1020,
                cost_micros: Some(10),
            })
        );
        assert_eq!(group.tickets.after.mean.unwrap().output, 50);
        assert_eq!(group.sessions.before.count, 0);
    }

    #[test]
    fn under_five_on_either_side_gives_counts_only() {
        let mut items: Vec<Item> = (0..4).map(|i| item(i * 2, 100, Some(1))).collect();
        items.extend((0..9).map(|i| item(100 + i * 2, 50, Some(1))));
        let pair = compare(&marked(50), &items, &items)[0].groups[0].tickets;
        assert!(!pair.enough());
        assert_eq!((pair.before.count, pair.after.count), (4, 9));
        assert_eq!((pair.before.mean, pair.after.mean), (None, None));
    }

    #[test]
    fn work_running_at_the_mark_is_left_out_and_groups_are_apart() {
        let mut items = vec![item(0, 1, None), item(10, 1, None), item(20, 1, None)];
        items.push(Item {
            difficulty: 3,
            ..item(20, 1, None)
        });
        items[1].end = at(12);
        let marks = vec![Mark {
            at: stamp(at(11)),
            name: "m".into(),
        }];
        let groups = &compare(&marks, &items, &[])[0].groups;
        let counts: Vec<(u8, usize, usize)> = groups
            .iter()
            .map(|g| (g.difficulty, g.tickets.before.count, g.tickets.after.count))
            .collect();
        assert_eq!(counts, [(2, 1, 1), (3, 0, 1)]);
    }

    fn record(start: i64, end: Option<i64>, prompts: u64) -> SessionRecord {
        SessionRecord {
            id: "s".into(),
            state: crate::session::SessionState::Ended,
            binding: crate::session::Binding::Scratch,
            workspace: String::new(),
            cwd: String::new(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: at(start),
            last_event_at: None,
            ended_at: end.map(at),
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts,
            tools: 0,
            skipped_lines: 0,
            account: None,
        }
    }

    #[test]
    fn a_ticket_adds_up_its_sessions_and_needs_all_of_them() {
        let retro: RetroRecord = serde_json::from_value(serde_json::json!({
            "v": 1, "session": "s", "read": "", "used": 100, "difficulty": 2.6,
            "summary": null, "facts": crate::retro::Facts::default(),
        }))
        .unwrap();
        let (first, second) = (record(1, Some(2), 1), record(5, Some(9), 1));
        let seen = |session, project: &str, output, record| Seen {
            session,
            record,
            project: Some(project.to_owned()),
            spend: Some(item(0, output, Some(1)).spend),
        };
        let small = seen(&first, "ws", 10, None);
        let large = seen(&second, "app", 30, Some(&retro));
        let ticket_item = |sessions: &[&Seen<'_>]| ticket_item(sessions, &[]);
        let got = ticket_item(&[&small, &large]).unwrap();
        assert_eq!((got.project.as_str(), got.difficulty), ("app", 3));
        assert_eq!((got.start, got.end), (at(1), at(9)));
        assert_eq!((got.spend.output, got.spend.cost_micros), (40, Some(2)));
        assert!(ticket_item(&[&small]).is_none(), "no difficulty");

        let running = record(1, None, 1);
        assert!(ticket_item(&[&seen(&running, "app", 1, None), &large]).is_none());
        let unknown = |session| Seen {
            session,
            record: None,
            project: None,
            spend: None,
        };
        assert!(ticket_item(&[&unknown(&first), &large]).is_none());
        let unasked = record(1, Some(2), 0);
        assert!(ticket_item(&[&unknown(&unasked), &large]).is_some());
    }

    #[test]
    fn a_model_without_a_price_has_tokens_and_no_cost() {
        let used = |model: &str| {
            let t = crate::usage::Tokens {
                input: 10,
                output: 1_000_000,
                cache_creation: 0,
                cache_read: 0,
            };
            spend_of(None, Some(&[(model.to_owned(), t)].into())).unwrap()
        };
        assert_eq!(used("claude-opus-5-6").cost_micros, Some(20_000_040));
        assert_eq!(used("something-new").cost_micros, None);
        assert_eq!(used("something-new").output, 1_000_000);
        assert!(used("something-new").text().ends_with("cost unknown"));
    }

    #[test]
    fn a_change_of_a_switch_model_or_kit_sets_a_mark() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        let mut settings = Settings::default();
        observe_at(&dirs, &settings, "1", at(0)).unwrap();
        observe_at(&dirs, &settings, "1", at(1)).unwrap();
        assert!(marks(&dirs).unwrap().is_empty());
        settings.trim_output = false;
        settings.models.build = "opus".into();
        observe_at(&dirs, &settings, "2", at(2)).unwrap();
        let names: Vec<String> = marks(&dirs).unwrap().into_iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            [
                "kit: 1 -> 2",
                "models.build: sonnet -> opus",
                "trim_output: on -> off",
            ]
        );
        assert_eq!(mark(&dirs, "  by   hand ").unwrap().name, "by hand");
        assert!(mark(&dirs, " ").is_err());
        assert_eq!(marks(&dirs).unwrap().len(), 4);
    }

    #[test]
    fn a_file_of_another_version_is_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        fs::create_dir_all(dirs.data_dir()).unwrap();
        fs::write(path(&dirs), "v = 2\n").unwrap();
        assert!(mark(&dirs, "x").is_err());
        assert_eq!(fs::read_to_string(path(&dirs)).unwrap(), "v = 2\n");
    }

    fn temp_dirs() -> (tempfile::TempDir, Dirs) {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        (tmp, dirs)
    }

    #[test]
    fn the_kit_is_known_by_its_files() {
        let (_tmp, dirs) = temp_dirs();
        observe(&dirs, &Settings::default()).unwrap();
        let text = fs::read_to_string(path(&dirs)).unwrap();
        let hex = text
            .split_once("kit = \"0.0.0-")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(hex, _)| hex);
        assert!(
            hex.is_some_and(|h| h.len() == 12 && h.bytes().all(|b| b.is_ascii_hexdigit())),
            "{text}"
        );
    }

    #[test]
    fn a_bare_kit_version_is_replaced_without_a_mark() {
        let (_tmp, dirs) = temp_dirs();
        fs::create_dir_all(dirs.data_dir()).unwrap();
        fs::write(path(&dirs), "v = 1\n[seen]\nkit = \"0.0.0\"\n").unwrap();
        observe(&dirs, &Settings::default()).unwrap();
        assert_eq!(marks(&dirs).unwrap(), Vec::new());
    }

    #[test]
    fn the_first_change_on_the_settings_page_is_marked() {
        let (_tmp, dirs) = temp_dirs();
        let before = Settings::default();
        let mut after = before.clone();
        after.models.build = "opus".into();
        observe_change(&dirs, &before, &after).unwrap();
        let names: Vec<String> = marks(&dirs).unwrap().into_iter().map(|m| m.name).collect();
        assert_eq!(names, ["models.build: sonnet -> opus"]);
    }

    #[test]
    fn work_on_another_computer_counts_for_its_ticket() {
        let retro = |session: &str, read: &str| -> RetroRecord {
            serde_json::from_value(serde_json::json!({
                "v": 1, "session": session, "read": read, "used": 100, "difficulty": 2.6,
                "summary": null, "facts": crate::retro::Facts::default(),
            }))
            .unwrap()
        };
        let here = retro("s", "");
        let mut there = retro("other", "1970-01-01T11:00:00Z");
        there.facts.usage = vec![row(Role::Main, 100, 7)];
        let session = record(5, Some(9), 1);
        let local = Seen {
            session: &session,
            record: Some(&here),
            project: Some("app".to_owned()),
            spend: Some(item(0, 30, Some(1)).spend),
        };
        let got = ticket_item(&[&local], &[&there]).unwrap();
        assert_eq!((got.spend.output, got.spend.cost_micros), (130, Some(8)));
        assert_eq!(got.end, at(11));
        assert_eq!(got.project, "app");
    }

    fn row(agent: Role, output: u64, cost: u64) -> UsageRow {
        UsageRow {
            model: "claude-opus-5-6".into(),
            agent,
            stage: None,
            tokens: TokenCounts {
                output,
                ..TokenCounts::default()
            },
            cost_micros: Some(cost),
        }
    }

    /// The spend of a record with `rows` when the usage record has counted `input` and `output`.
    fn counted_beyond(rows: Vec<UsageRow>, input: u64, output: u64) -> Spend {
        let mut retro: RetroRecord = serde_json::from_value(serde_json::json!({
            "v": 1, "session": "s", "read": "", "used": 100, "difficulty": 2.0,
            "summary": null, "facts": crate::retro::Facts::default(),
        }))
        .unwrap();
        retro.facts.usage = rows;
        let tokens = crate::usage::Tokens {
            input,
            output,
            cache_creation: 0,
            cache_read: 0,
        };
        let models = [("claude-opus-5-6".to_owned(), tokens)].into();
        spend_of(Some(&retro), Some(&models)).unwrap()
    }

    #[test]
    fn usage_after_the_retro_adds_to_the_recorded_cost() {
        let mut recorded = row(Role::Main, 1_000_000, 50_000_000);
        recorded.tokens.input = 10;
        let got = counted_beyond(vec![recorded], 10, 1_000_001);
        assert_eq!(got.cost_micros, Some(50_000_020));
    }

    #[test]
    fn rows_of_one_model_are_added_before_the_extra_is_priced() {
        let rows = vec![row(Role::Main, 600, 30_000), row(Role::Sub, 400, 20_000)];
        let got = counted_beyond(rows, 0, 1100);
        assert_eq!((got.output, got.cost_micros), (1100, Some(52_000)));
    }

    #[test]
    fn a_removed_worktree_counts_for_its_repository() {
        let (tmp, dirs) = temp_dirs();
        let repo = tmp.path().join("app");
        let tree = dirs.data_dir().join("worktrees").join("app").join("kiln-4");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(dirs.data_dir()).unwrap();
        let list = serde_json::json!({
            "v": 1, "worktrees": [], "removed": [{"path": tree, "repo": repo}],
        });
        fs::write(dirs.data_dir().join("worktrees.json"), list.to_string()).unwrap();
        assert_eq!(
            project(&dirs, &tree.join("sub").to_string_lossy()),
            Some(repo.to_string_lossy().into_owned())
        );
    }
}
