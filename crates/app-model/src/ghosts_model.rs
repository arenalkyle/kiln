//! What the Ghosts panel shows: one row per Ticket, in the order the user looks for them, with
//! why a queued one waits and what each stage took. Pure: `terminal_area/ghosts.rs` reads the
//! facts.

use std::collections::{BTreeMap, BTreeSet};

use kiln_core::ghost::director::State;
use kiln_core::ghost::pr_of;
use kiln_core::ghost::stage::{Run, Stage, Todo};
use kiln_core::settings::{MergeRule, Settings};
use kiln_core::time::OffsetDateTime;
use kiln_core::time::format_description::well_known::Rfc3339;
use serde_json::Value;

/// The groups of rows, first first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Waiting,
    Failed,
    Working,
    PrOpen,
    Queued,
    Finished,
}

/// A stage a Ghost went through: how long it was in it and what it used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passed {
    pub label: &'static str,
    pub secs: i64,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub ticket: String,
    pub title: String,
    pub group: Group,
    /// The stage in words.
    pub stage: &'static str,
    pub icon: &'static str,
    pub repo: String,
    /// Number and address.
    pub pr: Option<(u64, String)>,
    /// When the current stage began, in seconds since 1970.
    pub since: Option<i64>,
    pub tokens: u64,
    /// Why a queued one waits.
    pub reason: Option<String>,
    pub passed: Vec<Passed>,
    pub branch: Option<String>,
    pub base: Option<String>,
    /// The Tickets whose branches are stacked with this one, bottom first; empty when alone.
    pub stack: Vec<String>,
    pub doing: Option<String>,
    pub can_stop: bool,
    /// A stopped or failed one that can be taken up again.
    pub can_start: bool,
    /// Its conversation can be resumed in a pane.
    pub can_open: bool,
    /// The user took it over and has not given it back.
    pub taken: bool,
}

/// Everything the panel and its button show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub rows: Vec<Row>,
    /// Ghosts with a step running, whoever directs them.
    pub running: usize,
    /// Those this Kiln directs: they are its work.
    pub own: usize,
    /// Those this Kiln directs that are not among `own` and whose pull request it will merge
    /// once the checks pass: quitting would leave that undone.
    pub merging: usize,
    pub allowed: u32,
    pub tokens_today: u64,
    /// Why nothing is directed.
    pub error: Option<String>,
    /// The Tickets whose Ghost failed; `None` until the runs have been read.
    pub failed: Option<BTreeSet<String>>,
    /// The accounts its Ghosts are on; `None` is the first one.
    pub accounts: BTreeSet<Option<String>>,
}

/// The accounts Ghosts run on: of a step under way, and of the Tickets in `between` two steps.
pub fn accounts_at_work<'a>(
    runs: impl Iterator<Item = &'a Run>,
    between: Option<&BTreeSet<String>>,
) -> BTreeSet<Option<String>> {
    runs.filter(|r| r.running || between.is_some_and(|on| on.contains(&r.ticket)))
        .map(|r| r.account.clone())
        .collect()
}

/// The Tickets whose pull request Kiln will merge once the checks pass, with nothing asked of
/// the user first.
pub fn to_be_merged(
    settings: &Settings,
    runs: &BTreeMap<String, Run>,
    stop: &BTreeSet<String>,
) -> BTreeSet<String> {
    let when_green = |run: &Run| {
        let mut repos = settings.repos.iter();
        repos.any(|r| r.path == run.repo && r.merge == MergeRule::WhenGreen)
    };
    runs.values()
        .filter(|r| r.todo == Todo::Watch && !r.merged && !r.failed && !r.stopped && !r.taken)
        .filter(|r| r.cards.is_empty() && r.pr_card.is_none() && when_green(r))
        .filter(|r| !stop.contains("*") && !stop.contains(&r.ticket))
        .filter(|r| {
            let mut followers = runs.values().filter(|f| f.with.as_ref() == Some(&r.ticket));
            !followers.any(|f| f.stopped || stop.contains(&f.ticket))
        })
        .map(|r| r.ticket.clone())
        .collect()
}

/// What is known about a run besides its saved state.
#[derive(Debug, Clone)]
pub struct RunFacts {
    pub run: Run,
    pub title: String,
    pub repo: String,
    pub branch: Option<String>,
    pub doing: Option<String>,
    /// Used by the running step and not booked yet.
    pub unbooked: u64,
    pub blocked_by: Option<String>,
}

/// An allowed Ticket without a run.
#[derive(Debug, Clone)]
pub struct QueuedFacts {
    pub ticket: String,
    pub title: String,
    pub repo: String,
    pub account: Option<String>,
    pub blocked_by: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub on: bool,
    pub allowed: u32,
    pub stop_at_percent: u32,
    /// The share of the 5-hour limit used, by account.
    pub used: BTreeMap<Option<String>, u32>,
    pub runs: Vec<RunFacts>,
    /// In the order they would start.
    pub queued: Vec<QueuedFacts>,
    /// Tickets the user asked to stop, or `*`.
    pub stop: BTreeSet<String>,
    /// Tickets the user took over.
    pub taken: BTreeSet<String>,
    /// The director's log, oldest first.
    pub log: Vec<Value>,
    pub now: i64,
}

fn icon(stage: Stage) -> &'static str {
    match stage {
        Stage::Investigating => "icons/search.svg",
        Stage::Implementing => "icons/file-diff.svg",
        Stage::Testing => "icons/square-terminal.svg",
        Stage::Reviewing => "icons/book-open.svg",
        Stage::Fixing => "icons/history.svg",
        Stage::PrOpen => "icons/external-link.svg",
        Stage::Merged => "icons/check.svg",
        Stage::Waiting => "icons/hand.svg",
        Stage::Failed => "icons/triangle-alert.svg",
    }
}

const STAGES: [Stage; 9] = [
    Stage::Investigating,
    Stage::Implementing,
    Stage::Testing,
    Stage::Reviewing,
    Stage::Fixing,
    Stage::PrOpen,
    Stage::Merged,
    Stage::Waiting,
    Stage::Failed,
];

/// The log's lines about `ticket` since it was last taken from the queue: time and stage.
fn history(log: &[Value], ticket: &str) -> Vec<(i64, Stage)> {
    let mut lines = Vec::new();
    for line in log.iter().filter(|l| l["ticket"] == ticket) {
        if line["note"] == "taken from the queue" {
            lines.clear();
        }
        let ts = line["ts"].as_str();
        let ts = ts.and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok());
        let stage = STAGES.into_iter().find(|s| line["stage"] == s.name());
        if let (Some(ts), Some(stage)) = (ts, stage) {
            lines.push((ts.unix_timestamp(), stage));
        }
    }
    lines
}

/// When the last stage of `lines` began.
fn began(lines: &[(i64, Stage)]) -> Option<i64> {
    let (_, current) = lines.last()?;
    lines
        .iter()
        .rev()
        .take_while(|(_, s)| s == current)
        .last()
        .map(|(ts, _)| *ts)
}

/// The stages of `lines` in the order first entered, each with the time spent in it.
fn passed(lines: &[(i64, Stage)], tokens: &BTreeMap<String, u64>, now: i64) -> Vec<Passed> {
    let mut all: Vec<(Stage, i64)> = Vec::new();
    for (i, &(ts, stage)) in lines.iter().enumerate() {
        // A merged run is over: no time runs.
        let end = match lines.get(i + 1) {
            Some(&(next, _)) => next,
            None if stage == Stage::Merged => ts,
            None => now,
        };
        let secs = (end - ts).max(0);
        match all.iter_mut().find(|(s, _)| *s == stage) {
            Some((_, total)) => *total += secs,
            None => all.push((stage, secs)),
        }
    }
    all.into_iter()
        .map(|(stage, secs)| Passed {
            label: stage.label(),
            secs,
            tokens: tokens.get(stage.name()).copied().unwrap_or_default(),
        })
        .collect()
}

/// Why a Ticket that could go on does not.
fn reason(
    facts: &Facts,
    account: &Option<String>,
    blocked_by: Option<&str>,
    running: usize,
) -> String {
    if let Some(blocker) = blocked_by {
        return format!("blocked by {blocker}");
    }
    if !facts.on {
        return "Ghosts are off".to_owned();
    }
    match facts.used.get(account) {
        Some(used) if *used >= facts.stop_at_percent => format!("5h limit at {used}%"),
        _ if running >= facts.allowed as usize => format!("{running} already running"),
        _ => "next up".to_owned(),
    }
}

/// The Tickets stacked with `ticket`, bottom first.
fn stack(runs: &[RunFacts], ticket: &str) -> Vec<String> {
    let below = |t: &str| {
        runs.iter()
            .find(|r| r.run.ticket == t)
            .and_then(|r| r.run.below.as_deref())
    };
    let mut bottom = ticket;
    let mut seen = BTreeSet::from([bottom]);
    while let Some(next) = below(bottom).filter(|n| seen.insert(n)) {
        bottom = next;
    }
    let mut stack = vec![bottom.to_owned()];
    let mut i = 0;
    while i < stack.len() {
        for r in runs {
            if r.run.below.as_ref() == Some(&stack[i]) && !stack.contains(&r.run.ticket) {
                stack.push(r.run.ticket.clone());
            }
        }
        i += 1;
    }
    if stack.len() == 1 {
        stack.clear();
    }
    stack
}

/// `TIX-2` before `TIX-10`.
fn natural(id: &str) -> Vec<(u64, String)> {
    id.split(['-', '.'])
        .map(|part| (part.parse().unwrap_or_default(), part.to_owned()))
        .collect()
}

fn short(commit: &str) -> String {
    if commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        commit[..8].to_owned()
    } else {
        commit.to_owned()
    }
}

fn run_row(facts: &Facts, state: &State, f: &RunFacts, running: usize) -> Option<Row> {
    let run = &f.run;
    let stopped =
        run.stopped || facts.stop.contains("*") || facts.stop.contains(run.ticket.as_str());
    let lines = history(&facts.log, &run.ticket);
    let watch = run.todo == Todo::Watch;
    let group = if run.failed {
        Group::Failed
    } else if !run.cards.is_empty() {
        Group::Waiting
    } else if watch && run.merged {
        // Finished today, in UTC, as the usage totals count days.
        let day = |secs: i64| secs.div_euclid(86_400);
        if lines
            .last()
            .is_none_or(|(ts, _)| day(*ts) != day(facts.now))
        {
            return None;
        }
        Group::Finished
    } else if watch {
        Group::PrOpen
    } else if run.running {
        Group::Working
    } else if stopped || run.todo != Todo::OpenPr {
        Group::Queued
    } else {
        Group::Working
    };
    let why = if stopped && !matches!(group, Group::Failed | Group::Finished) {
        Some("stopped".to_owned())
    } else {
        (group == Group::Queued)
            .then(|| reason(facts, &run.account, f.blocked_by.as_deref(), running))
    };
    let stage = run.stage();
    let taken = facts.taken.contains(&run.ticket);
    let (words, sign) = if taken {
        ("Taken over", "icons/hand.svg")
    } else if group == Group::Queued {
        ("Queued", "icons/clock.svg")
    } else {
        (stage.label(), icon(stage))
    };
    let target = if run.target.is_empty() {
        short(&run.base)
    } else {
        run.target.clone()
    };
    Some(Row {
        ticket: run.ticket.clone(),
        title: f.title.clone(),
        group,
        stage: words,
        icon: sign,
        repo: f.repo.clone(),
        pr: pr_of(state, run).map(|(number, url)| (number, url.to_owned())),
        since: began(&lines),
        tokens: run.tokens.values().sum::<u64>() + f.unbooked,
        reason: why.filter(|_| !taken),
        passed: passed(&lines, &run.tokens, facts.now),
        branch: f.branch.clone(),
        base: (!target.is_empty()).then_some(target),
        stack: stack(&facts.runs, &run.ticket),
        doing: f
            .doing
            .clone()
            .filter(|_| group == Group::Working && !taken),
        can_stop: !stopped
            && !taken
            && matches!(
                group,
                Group::Waiting | Group::Working | Group::PrOpen | Group::Queued
            ),
        can_start: facts.on
            && !taken
            && (group == Group::Failed || (stopped && !run.running && group != Group::Finished)),
        can_open: !run.worktree.as_os_str().is_empty() && group != Group::Finished,
        taken,
    })
}

/// The rows in their order. `running` counts the runs with a step running.
pub fn rows(facts: &Facts) -> Vec<Row> {
    let running = facts.runs.iter().filter(|r| r.run.running).count();
    let state = State {
        runs: facts
            .runs
            .iter()
            .map(|f| (f.run.ticket.clone(), f.run.clone()))
            .collect(),
    };
    let mut rows: Vec<Row> = facts
        .runs
        .iter()
        .filter_map(|r| run_row(facts, &state, r, running))
        .collect();
    rows.sort_by_cached_key(|r| (r.group, natural(&r.ticket)));
    let at = rows.partition_point(|r| r.group <= Group::Queued);
    let queued = facts.queued.iter().map(|q| {
        let stopped = facts.stop.contains("*") || facts.stop.contains(q.ticket.as_str());
        let why = if stopped {
            "stopped".to_owned()
        } else {
            reason(facts, &q.account, q.blocked_by.as_deref(), running)
        };
        Row {
            ticket: q.ticket.clone(),
            title: q.title.clone(),
            group: Group::Queued,
            stage: "Queued",
            icon: "icons/clock.svg",
            repo: q.repo.clone(),
            pr: None,
            since: None,
            tokens: 0,
            reason: Some(why),
            passed: Vec::new(),
            branch: None,
            base: None,
            stack: Vec::new(),
            doing: None,
            can_stop: !stopped,
            can_start: facts.on && stopped,
            can_open: false,
            taken: false,
        }
    });
    let queued: Vec<Row> = queued.collect();
    rows.splice(at..at, queued);
    rows
}

/// The title bar button's tooltip.
pub fn working_tip(running: usize) -> String {
    match running {
        0 => "No Ghost working".to_owned(),
        1 => "1 Ghost working".to_owned(),
        n => format!("{n} Ghosts working"),
    }
}

/// `45 s`, `12 min`, `3 h 5 min`.
pub fn lasted(secs: i64) -> String {
    let secs = secs.max(0);
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn facts_of(run: Run) -> RunFacts {
        RunFacts {
            title: format!("Title of {}", run.ticket),
            run,
            repo: "one".into(),
            branch: None,
            doing: Some("Edit a file".into()),
            unbooked: 0,
            blocked_by: None,
        }
    }

    fn run(ticket: &str, change: impl FnOnce(&mut Run)) -> RunFacts {
        let mut run = Run::new(ticket);
        change(&mut run);
        facts_of(run)
    }

    fn line(ts: &str, ticket: &str, stage: &str, note: &str) -> Value {
        json!({ "ts": ts, "ticket": ticket, "stage": stage, "note": note })
    }

    fn at(ts: &str) -> i64 {
        OffsetDateTime::parse(ts, &Rfc3339)
            .unwrap()
            .unix_timestamp()
    }

    #[test]
    fn a_ghost_is_on_its_account_while_a_step_runs_and_between_two() {
        let on = |ticket, account: Option<&str>, running| {
            let mut run = Run::new(ticket);
            run.account = account.map(str::to_owned);
            run.running = running;
            run
        };
        let runs = [
            on("a", Some("work"), true),
            on("b", None, false),
            on("c", Some("idle"), false),
        ];
        let between = BTreeSet::from(["b".to_owned()]);
        assert_eq!(
            accounts_at_work(runs.iter(), Some(&between)),
            BTreeSet::from([None, Some("work".to_owned())])
        );
        assert_eq!(accounts_at_work(runs.iter(), None).len(), 1);
    }

    fn base() -> Facts {
        Facts {
            on: true,
            allowed: 2,
            stop_at_percent: 80,
            now: at("2026-05-02T12:00:00Z"),
            ..Facts::default()
        }
    }

    #[test]
    fn a_taken_ticket_offers_open_and_give_back_only() {
        let mut facts = base();
        facts.runs = vec![run("T-1", |r| {
            r.running = true;
            r.worktree = "tree".into();
        })];
        facts.taken = BTreeSet::from(["T-1".to_owned()]);
        let row = &rows(&facts)[0];
        assert_eq!(row.stage, "Taken over");
        assert!(row.taken && row.can_open);
        assert!(!row.can_stop && !row.can_start && row.doing.is_none());
    }

    #[test]
    fn waiting_failed_working_open_queued_then_finished_today() {
        let mut facts = base();
        let merged = |r: &mut Run| {
            r.todo = Todo::Watch;
            r.merged = true;
        };
        facts.runs = vec![
            run("T-1", merged),
            run("T-2", |r| r.todo = Todo::Watch),
            run("T-3", |r| r.running = true),
            run("T-4", |r| r.failed = true),
            run("T-10", |r| r.cards = vec!["c".into()]),
            run("T-9", |r| r.cards = vec!["d".into()]),
            run("T-5", |r| r.stopped = true),
            run("T-6", merged),
        ];
        facts.queued = vec![QueuedFacts {
            ticket: "T-7".into(),
            title: "Seven".into(),
            repo: "one".into(),
            account: None,
            blocked_by: None,
        }];
        facts.log = vec![
            line("2026-05-02T01:00:00Z", "T-1", "merged", "merged"),
            line("2026-05-01T23:00:00Z", "T-6", "merged", "merged"),
        ];
        let rows = rows(&facts);
        let order: Vec<&str> = rows.iter().map(|r| r.ticket.as_str()).collect();
        // T-6 was merged yesterday.
        assert_eq!(
            order,
            ["T-9", "T-10", "T-4", "T-3", "T-2", "T-5", "T-7", "T-1"]
        );
        assert_eq!(rows[0].stage, "Waiting for you");
        assert_eq!(rows[3].doing.as_deref(), Some("Edit a file"));
        assert_eq!(rows[5].reason.as_deref(), Some("stopped"));
        assert!(!rows[5].can_stop && rows[6].can_stop && rows[4].can_stop && !rows[7].can_stop);
    }

    #[test]
    fn a_queued_ticket_says_why_it_waits() {
        let mut facts = base();
        let queued = |blocked: Option<&str>| QueuedFacts {
            ticket: "T-1".into(),
            title: String::new(),
            repo: String::new(),
            account: None,
            blocked_by: blocked.map(str::to_owned),
        };
        let why = |facts: &Facts| rows(facts).last().unwrap().reason.clone().unwrap();
        facts.queued = vec![queued(Some("TIX-3"))];
        assert_eq!(why(&facts), "blocked by TIX-3");
        facts.queued = vec![queued(None)];
        assert_eq!(why(&facts), "next up");
        facts.used.insert(None, 82);
        assert_eq!(why(&facts), "5h limit at 82%");
        facts.used.clear();
        facts.allowed = 1;
        facts.runs = vec![run("T-2", |r| r.running = true)];
        assert_eq!(why(&facts), "1 already running");
        facts.on = false;
        assert_eq!(why(&facts), "Ghosts are off");
        facts.on = true;
        facts.stop.insert("*".into());
        assert_eq!(why(&facts), "stopped");
    }

    #[test]
    fn stages_since_the_queue_each_with_time_and_tokens() {
        let mut facts = base();
        facts.runs = vec![run("T-1", |r| {
            r.todo = Todo::Check;
            r.running = true;
            r.tokens = BTreeMap::from([("investigating".into(), 100), ("fixing".into(), 7)]);
        })];
        facts.runs[0].unbooked = 3;
        let t = "2026-05-02T11:";
        let log =
            |min: &str, stage: &str, note: &str| line(&format!("{t}{min}:00Z"), "T-1", stage, note);
        facts.log = vec![
            log("00", "testing", "an earlier try"),
            log("10", "investigating", "taken from the queue"),
            log("20", "testing", "step ended"),
            log("30", "fixing", "step ended"),
            log("40", "testing", "step ended"),
            log("50", "testing", "step started"),
        ];
        let row = rows(&facts).remove(0);
        let took: Vec<(&str, i64, u64)> = row
            .passed
            .iter()
            .map(|p| (p.label, p.secs, p.tokens))
            .collect();
        assert_eq!(
            took,
            [
                ("Investigating", 600, 100),
                ("Testing", 1800, 0),
                ("Fixing", 600, 7)
            ]
        );
        assert_eq!(row.since, Some(at("2026-05-02T11:40:00Z")));
        assert_eq!(row.tokens, 110);
    }

    #[test]
    fn a_stopped_or_failed_ghost_can_be_started_and_an_open_pr_held_back() {
        let mut facts = base();
        facts.runs = vec![
            run("T-1", |r| r.todo = Todo::Watch),
            run("T-2", |r| {
                r.todo = Todo::Watch;
                r.stopped = true;
            }),
            run("T-3", |r| r.failed = true),
            run("T-4", |r| r.stopped = true),
        ];
        let by_ticket = |facts: &Facts| -> Vec<(String, bool, bool, Option<String>)> {
            let mut all: Vec<_> = rows(facts)
                .into_iter()
                .map(|r| (r.ticket, r.can_stop, r.can_start, r.reason))
                .collect();
            all.sort();
            all
        };
        let stopped = || Some("stopped".to_owned());
        assert_eq!(
            by_ticket(&facts),
            [
                ("T-1".to_owned(), true, false, None),
                ("T-2".to_owned(), false, true, stopped()),
                ("T-3".to_owned(), false, true, None),
                ("T-4".to_owned(), false, true, stopped()),
            ]
        );
        // A stop asked for on the command line shows on an open pull request too.
        facts.stop.insert("T-1".into());
        assert_eq!(by_ticket(&facts)[0].3, stopped());
        facts.on = false;
        assert!(rows(&facts).iter().all(|r| !r.can_start));
    }

    #[test]
    fn a_stack_reads_from_the_bottom() {
        let mut facts = base();
        facts.runs = vec![
            run("T-3", |r| r.below = Some("T-2".into())),
            run("T-2", |r| r.below = Some("T-1".into())),
            run("T-1", |_| {}),
            run("T-4", |_| {}),
        ];
        assert_eq!(stack(&facts.runs, "T-2"), ["T-1", "T-2", "T-3"]);
        assert!(stack(&facts.runs, "T-4").is_empty());
    }

    #[test]
    fn words_for_time_and_the_button() {
        assert_eq!(
            [lasted(45), lasted(720), lasted(11_100)],
            ["45 s", "12 min", "3 h 5 min"]
        );
        assert_eq!(working_tip(3), "3 Ghosts working");
        assert_eq!(working_tip(1), "1 Ghost working");
    }
}
