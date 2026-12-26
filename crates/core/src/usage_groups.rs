use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::index::IndexedTicket;
use crate::retro::{TokenCounts, list_cost_micros};
use crate::session::{Binding, SessionRecord};
use crate::ticket::TicketId;
use crate::usage::{SessionUsage, Tokens, UsageReport};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupUse {
    pub label: String,
    pub today: Tokens,
    pub week: Tokens,
    pub cost_today: Option<u64>,
    pub cost_week: Option<u64>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Repository {
    Checkout(PathBuf),
    Outside,
    Elsewhere,
}

impl GroupUse {
    fn empty() -> Self {
        Self {
            label: String::new(),
            today: Tokens::default(),
            week: Tokens::default(),
            cost_today: None,
            cost_week: None,
        }
    }

    fn add(&mut self, session: &SessionUsage) {
        self.today.add(&session.periods.today);
        self.week.add(&session.periods.week);
        for (model, periods) in &session.models {
            add_cost(&mut self.cost_today, model, &periods.today);
            add_cost(&mut self.cost_week, model, &periods.week);
        }
    }
}

fn add_cost(sum: &mut Option<u64>, model: &str, tokens: &Tokens) {
    if tokens.total() == 0 {
        return;
    }
    let counts = TokenCounts {
        input: tokens.input,
        cache_write: tokens.cache_creation,
        cache_read: tokens.cache_read,
        output: tokens.output,
    };
    if let Some(cost) = list_cost_micros(model, &counts) {
        *sum = Some(sum.unwrap_or(0).saturating_add(cost));
    }
}

pub fn by_repository(
    report: &UsageReport,
    sessions: &[SessionRecord],
    repo_of: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<GroupUse> {
    let mut groups: BTreeMap<Repository, GroupUse> = BTreeMap::new();
    for used in &report.sessions {
        let key = match sessions.iter().find(|s| s.id == used.session) {
            Some(record) => repo_of(&record.cwd).map_or(Repository::Outside, Repository::Checkout),
            None => Repository::Elsewhere,
        };
        groups.entry(key).or_insert_with(GroupUse::empty).add(used);
    }
    let checkouts: Vec<PathBuf> = groups
        .keys()
        .filter_map(|key| match key {
            Repository::Checkout(path) => Some(path.clone()),
            _ => None,
        })
        .collect();
    for (key, group) in &mut groups {
        group.label = match key {
            Repository::Checkout(path) => name_among(path, &checkouts),
            Repository::Outside => "No repository".to_owned(),
            Repository::Elsewhere => "Other Workspaces".to_owned(),
        };
    }
    sorted(groups.into_values())
}

fn name_among(path: &Path, all: &[PathBuf]) -> String {
    for depth in 1.. {
        let Some(name) = tail(path, depth) else {
            break;
        };
        let same = |other: &&PathBuf| tail(other, depth).as_ref() == Some(&name);
        if all.iter().filter(same).count() == 1 {
            return name;
        }
    }
    path.to_string_lossy().into_owned()
}

fn tail(path: &Path, depth: usize) -> Option<String> {
    let names: Vec<_> = path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    let from = names.len().checked_sub(depth)?;
    (depth > 0 && from < names.len()).then(|| names[from..].join("/"))
}

pub fn by_parent_ticket(
    report: &UsageReport,
    sessions: &[SessionRecord],
    tickets: &[IndexedTicket],
) -> Vec<GroupUse> {
    let listed: HashMap<&TicketId, &IndexedTicket> = tickets.iter().map(|t| (&t.id, t)).collect();
    let mut groups: BTreeMap<TicketId, GroupUse> = BTreeMap::new();
    for used in &report.sessions {
        let bound = sessions
            .iter()
            .find(|s| s.id == used.session)
            .and_then(|s| match &s.binding {
                Binding::Ticket(id) => TicketId::parse(id).ok(),
                _ => None,
            });
        if let Some(id) = bound {
            let top = top_of(id, &listed);
            groups.entry(top).or_insert_with(GroupUse::empty).add(used);
        }
    }
    for (id, group) in &mut groups {
        group.label = match listed.get(id) {
            Some(ticket) => format!("{} \u{b7} {}", ticket.id, ticket.title),
            None => format!("{id} \u{b7} deleted"),
        };
    }
    sorted(groups.into_values())
}

fn top_of(mut id: TicketId, listed: &HashMap<&TicketId, &IndexedTicket>) -> TicketId {
    let mut seen = HashSet::new();
    loop {
        seen.insert(id.clone());
        let parent = listed
            .get(&id)
            .and_then(|t| t.parent.clone())
            .or_else(|| id.parent());
        match parent {
            Some(parent) if !seen.contains(&parent) => id = parent,
            _ => return id,
        }
    }
}

fn sorted(groups: impl Iterator<Item = GroupUse>) -> Vec<GroupUse> {
    let mut rows: Vec<GroupUse> = groups.filter(|g| g.week.total() > 0).collect();
    rows.sort_by(|a, b| {
        b.cost_week
            .cmp(&a.cost_week)
            .then_with(|| b.week.total().cmp(&a.week.total()))
            .then_with(|| a.label.cmp(&b.label))
    });
    rows
}

#[cfg(test)]
mod tests {
    use time::OffsetDateTime;

    use super::*;
    use crate::session::SessionState;
    use crate::ticket::State;
    use crate::usage::Periods;

    const OPUS: &str = "claude-opus-5-6";

    fn record(id: &str, binding: Binding, cwd: &str) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            state: SessionState::Ended,
            binding,
            workspace: String::new(),
            cwd: cwd.into(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: OffsetDateTime::UNIX_EPOCH,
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
        }
    }

    fn used(sessions: &[(&str, Tokens)]) -> UsageReport {
        let sessions = sessions
            .iter()
            .map(|(id, tokens)| {
                let periods = Periods {
                    today: *tokens,
                    window: Tokens::default(),
                    week: *tokens,
                };
                SessionUsage {
                    session: (*id).into(),
                    periods,
                    models: BTreeMap::from([(OPUS.to_owned(), periods)]),
                }
            })
            .collect();
        UsageReport {
            sessions,
            ..UsageReport::default()
        }
    }

    fn input(n: u64) -> Tokens {
        Tokens {
            input: n,
            ..Tokens::default()
        }
    }

    fn labels(rows: &[GroupUse]) -> Vec<&str> {
        rows.iter().map(|r| r.label.as_str()).collect()
    }

    #[test]
    fn a_worktree_counts_for_its_main_checkout() {
        let each = Tokens {
            input: 1000,
            output: 100,
            cache_creation: 400,
            cache_read: 10_000,
        };
        let report = used(&[("a", each), ("b", each)]);
        let sessions = [
            record("a", Binding::Scratch, "/code/kiln"),
            record("b", Binding::Scratch, "/code/kiln-trees/fix"),
        ];
        let rows = by_repository(&report, &sessions, &|_| Some(PathBuf::from("/code/kiln")));
        assert_eq!(labels(&rows), ["kiln"]);
        assert_eq!(rows[0].week.total(), 23_000);
        assert_eq!(rows[0].cost_today, Some(20_000));
        assert_eq!(rows[0].cost_week, Some(20_000));
    }

    #[test]
    fn work_outside_a_repository_is_one_row() {
        let report = used(&[("a", input(1000)), ("b", input(500))]);
        let sessions = [record("a", Binding::Scratch, "/tmp")];
        let rows = by_repository(&report, &sessions, &|_| None);
        assert_eq!(labels(&rows), ["No repository", "Other Workspaces"]);
    }

    #[test]
    fn two_repositories_with_one_name_show_their_parent() {
        let report = used(&[("a", input(2000)), ("b", input(1000))]);
        let sessions = [
            record("a", Binding::Scratch, "/work/kiln"),
            record("b", Binding::Scratch, "/play/kiln"),
        ];
        let rows = by_repository(&report, &sessions, &|cwd| Some(PathBuf::from(cwd)));
        assert_eq!(labels(&rows), ["work/kiln", "play/kiln"]);
        assert_eq!(rows[0].cost_week, Some(8000));
        assert_eq!(rows[1].cost_week, Some(4000));
    }

    #[test]
    fn checkouts_with_equal_parent_and_folder_names_are_told_apart() {
        let report = used(&[
            ("a", input(4000)),
            ("b", input(3000)),
            ("c", input(2000)),
            ("d", input(1000)),
            ("e", input(500)),
        ]);
        let sessions = [
            record("a", Binding::Scratch, "/a/work/kiln"),
            record("b", Binding::Scratch, "/b/work/kiln"),
            record("c", Binding::Scratch, "/play/app"),
            record("d", Binding::Scratch, "/x/play/app"),
            record("e", Binding::Scratch, "/c/work/kiln"),
        ];
        let rows = by_repository(&report, &sessions, &|cwd| Some(PathBuf::from(cwd)));
        assert_eq!(
            labels(&rows),
            [
                "a/work/kiln",
                "b/work/kiln",
                "/play/app",
                "x/play/app",
                "c/work/kiln"
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_checkouts_with_equal_names_are_told_apart() {
        let report = used(&[
            ("a", input(4000)),
            ("b", input(3000)),
            ("c", input(2000)),
            ("d", input(1000)),
        ]);
        let sessions = [
            record("a", Binding::Scratch, r"C:\work\kiln"),
            record("b", Binding::Scratch, r"D:\work\kiln"),
            record("c", Binding::Scratch, r"C:\play\kiln"),
            record("d", Binding::Scratch, r"C:\old\work\kiln"),
        ];
        let rows = by_repository(&report, &sessions, &|cwd| Some(PathBuf::from(cwd)));
        assert_eq!(
            labels(&rows),
            [
                r"C:\work\kiln",
                r"D:\work\kiln",
                "play/kiln",
                "old/work/kiln"
            ]
        );
    }

    #[test]
    fn only_a_grandchild_worked_on_lists_the_top_ticket_once() {
        let report = used(&[("a", input(1000))]);
        let session = record("a", Binding::Ticket("kiln-1.2.3".into()), "/code");
        let sessions = [session.clone(), session];
        let tickets = [IndexedTicket {
            id: TicketId::parse("kiln-1").unwrap(),
            title: "Title".into(),
            state: State::InProgress,
            priority: None,
            labels: Vec::new(),
            parent: None,
            created: OffsetDateTime::UNIX_EPOCH,
            updated: OffsetDateTime::UNIX_EPOCH,
            closed: None,
            path: PathBuf::new(),
        }];
        let rows = by_parent_ticket(&report, &sessions, &tickets);
        assert_eq!(labels(&rows), ["kiln-1 \u{b7} Title"]);
        assert_eq!(rows[0].week.input, 1000);
    }

    #[test]
    fn a_deleted_ticket_shows_its_id() {
        let report = used(&[("a", input(1000))]);
        let sessions = [record("a", Binding::Ticket("kiln-7.1".into()), "/code")];
        let rows = by_parent_ticket(&report, &sessions, &[]);
        assert_eq!(labels(&rows), ["kiln-7 \u{b7} deleted"]);
    }
}
