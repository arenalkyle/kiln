//! View model of the ticket sidebar (6.1): grouping, filtering, child ordering, quick-create
//! token parsing. Pure functions over a [`Snapshot`] of the index; no GPUI, unit-tested.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use kiln_core::index::IndexedTicket;
use kiln_core::session::{Binding, SessionRecord, SessionState};
use kiln_core::settings::Repo;
use kiln_core::ticket::{Priority, State, TicketId, repo_name};

const DAY: i64 = 86_400;

/// Everything the sidebar shows, read from the index in one go.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// Every indexed Ticket (Done ones included; retention is applied by [`build`]).
    pub tickets: Vec<IndexedTicket>,
    /// `(blocker, blocked)` pairs.
    pub edges: Vec<(TicketId, TicketId)>,
    pub sessions: Vec<SessionRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    /// Not Started Tickets, ready or blocked. A display name: files keep their states.
    Todo,
    InProgress,
    Done,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Todo, Group::InProgress, Group::Done];

    pub fn title(self) -> &'static str {
        match self {
            Self::Todo => "Todo",
            Self::InProgress => "In Progress",
            Self::Done => "Done",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub state: State,
    pub priority: Option<Priority>,
    pub labels: Vec<String>,
    /// 0 for a top row; 1 and more when the parent is in the same group.
    pub depth: u8,
    /// A Session that has not ended is bound to this Ticket.
    pub running: bool,
    /// Unfinished blockers (filled for every row).
    pub blocked_by: Vec<String>,
}

/// What a row in Todo says about whether it can start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    Ready,
    Blocked,
}

impl Badge {
    pub fn title(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Blocked => "Blocked",
        }
    }
}

impl Row {
    /// Only Not Started Tickets (the Todo group) carry one.
    pub fn badge(&self) -> Option<Badge> {
        let badge = if self.blocked_by.is_empty() {
            Badge::Ready
        } else {
            Badge::Blocked
        };
        (self.state == State::NotStarted).then_some(badge)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Groups {
    pub todo: Vec<Row>,
    pub in_progress: Vec<Row>,
    pub done: Vec<Row>,
    /// Done Tickets older than the retention window (not in `done` unless `show_all`).
    pub hidden_done: usize,
}

impl Groups {
    pub fn rows(&self, g: Group) -> &[Row] {
        match g {
            Group::Todo => &self.todo,
            Group::InProgress => &self.in_progress,
            Group::Done => &self.done,
        }
    }
}

/// Options for [`build`].
#[derive(Debug, Clone)]
pub struct BuildOptions<'a> {
    pub filter: &'a str,
    pub retention_days: u32,
    pub show_all_done: bool,
    /// Unix seconds.
    pub now: i64,
}

fn key(id: &TicketId) -> String {
    id.to_string().to_ascii_lowercase()
}

/// IDs (lower case) of Tickets that have a non-Done Ticket blocking them.
pub fn blockers_of(s: &Snapshot) -> HashMap<String, Vec<String>> {
    let state: HashMap<String, State> = s.tickets.iter().map(|t| (key(&t.id), t.state)).collect();
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (from, to) in &s.edges {
        if state.get(&key(from)).is_some_and(|st| *st != State::Done) {
            out.entry(key(to)).or_default().push(from.to_string());
        }
    }
    for v in out.values_mut() {
        v.sort();
        v.dedup();
    }
    out
}

/// Lower-case IDs of Tickets with a Session that has not ended.
pub fn running_ids(sessions: &[SessionRecord]) -> HashSet<String> {
    sessions
        .iter()
        .filter(|s| s.state != SessionState::Ended)
        .filter_map(|s| match &s.binding {
            Binding::Ticket(id) => Some(id.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

fn priority_rank(p: Option<Priority>) -> u8 {
    match p {
        Some(Priority::Urgent) => 0,
        Some(Priority::High) => 1,
        Some(Priority::Medium) => 2,
        Some(Priority::Low) => 3,
        None => 4,
    }
}

/// Substring match (case-insensitive) on ID, title and labels. An empty filter matches all.
pub fn matches_filter(t: &IndexedTicket, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    f.is_empty()
        || t.id.to_string().to_lowercase().contains(&f)
        || t.title.to_lowercase().contains(&f)
        || t.labels.iter().any(|l| l.to_lowercase().contains(&f))
}

fn closed_at(t: &IndexedTicket) -> i64 {
    t.closed.unwrap_or(t.updated).unix_timestamp()
}

/// Groups the Tickets: Todo (Not Started; ready ones before blocked ones), In Progress and
/// Done (within retention unless `show_all_done`).
pub fn build(s: &Snapshot, o: &BuildOptions<'_>) -> Groups {
    let blockers = blockers_of(s);
    let running = running_ids(&s.sessions);
    let cutoff = o.now - i64::from(o.retention_days) * DAY;
    let mut g = Groups::default();
    let mut members: [Vec<&IndexedTicket>; 3] = Default::default();
    for t in &s.tickets {
        if !matches_filter(t, o.filter) {
            continue;
        }
        let slot = match t.state {
            State::InProgress => 1,
            State::NotStarted => 0,
            State::Done => {
                if !o.show_all_done && closed_at(t) < cutoff {
                    g.hidden_done += 1;
                    continue;
                }
                2
            }
        };
        members[slot].push(t);
    }
    let row_of = |t: &IndexedTicket, depth: u8| Row {
        id: t.id.to_string(),
        title: t.title.clone(),
        state: t.state,
        priority: t.priority,
        labels: t.labels.clone(),
        depth,
        running: running.contains(&key(&t.id)),
        blocked_by: blockers.get(&key(&t.id)).cloned().unwrap_or_default(),
    };
    for (i, group) in Group::ALL.iter().enumerate() {
        let done = *group == Group::Done;
        let blocked = (*group == Group::Todo).then_some(&blockers);
        let rows = ordered(&members[i], done, blocked, &row_of);
        match group {
            Group::Todo => g.todo = rows,
            Group::InProgress => g.in_progress = rows,
            Group::Done => g.done = rows,
        }
    }
    g
}

/// Orders one group: top rows by priority then ID (Done: newest first; those in `blocked`
/// after the others), each followed by its
/// children (same group) indented, depth-first.
fn ordered(
    members: &[&IndexedTicket],
    done: bool,
    blocked: Option<&HashMap<String, Vec<String>>>,
    row_of: &impl Fn(&IndexedTicket, u8) -> Row,
) -> Vec<Row> {
    let present: HashSet<String> = members.iter().map(|t| key(&t.id)).collect();
    let mut children: HashMap<String, Vec<&IndexedTicket>> = HashMap::new();
    let mut roots: Vec<&IndexedTicket> = Vec::new();
    for t in members {
        match t.parent.as_ref().map(key).filter(|p| present.contains(p)) {
            Some(p) if p != key(&t.id) => children.entry(p).or_default().push(t),
            _ => roots.push(t),
        }
    }
    let sort = |v: &mut Vec<&IndexedTicket>| {
        if done {
            v.sort_by(|a, b| closed_at(b).cmp(&closed_at(a)).then(a.id.cmp(&b.id)));
        } else {
            let held = |t: &IndexedTicket| blocked.is_some_and(|b| b.contains_key(&key(&t.id)));
            v.sort_by(|a, b| {
                held(a)
                    .cmp(&held(b))
                    .then(priority_rank(a.priority).cmp(&priority_rank(b.priority)))
                    .then(a.id.cmp(&b.id))
            });
        }
    };
    sort(&mut roots);
    for v in children.values_mut() {
        v.sort_by(|a, b| a.id.cmp(&b.id));
    }
    let mut out = Vec::with_capacity(members.len());
    let mut seen: HashSet<String> = HashSet::new();
    let mut stack: Vec<(&IndexedTicket, u8)> = roots.iter().rev().map(|t| (*t, 0)).collect();
    while let Some((t, depth)) = stack.pop() {
        if !seen.insert(key(&t.id)) {
            continue;
        }
        out.push(row_of(t, depth));
        if let Some(kids) = children.get(&key(&t.id)) {
            for k in kids.iter().rev() {
                stack.push((k, depth.saturating_add(1).min(6)));
            }
        }
    }
    out
}

/// One line of the flattened list.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Header {
        group: Group,
        count: usize,
        collapsed: bool,
        /// Only for Done: how many are hidden by retention (or 0 with `show_all` on).
        hidden: usize,
        show_all: bool,
    },
    Row(Row),
}

/// The visible lines: a header per non-empty group (Done also when something is hidden), then
/// its rows unless collapsed.
pub fn flatten(g: &Groups, collapsed: &HashSet<Group>, show_all_done: bool) -> Vec<Item> {
    let mut out = Vec::new();
    for group in Group::ALL {
        let rows = g.rows(group);
        let hidden = if group == Group::Done {
            g.hidden_done
        } else {
            0
        };
        let toggle = group == Group::Done && (hidden > 0 || show_all_done);
        if rows.is_empty() && !toggle {
            continue;
        }
        let is_collapsed = collapsed.contains(&group);
        out.push(Item::Header {
            group,
            count: rows.len(),
            collapsed: is_collapsed,
            hidden,
            show_all: show_all_done,
        });
        if !is_collapsed {
            out.extend(rows.iter().cloned().map(Item::Row));
        }
    }
    out
}

/// The index in `items` of the Row to select after moving `delta` rows from `current` (an ID).
/// With no current selection, moving down picks the first Row and moving up the last.
pub fn move_selection(items: &[Item], current: Option<&str>, delta: i32) -> Option<usize> {
    let rows: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| matches!(i, Item::Row(_)))
        .map(|(n, _)| n)
        .collect();
    if rows.is_empty() {
        return None;
    }
    let pos = current.and_then(|id| {
        rows.iter()
            .position(|&n| matches!(&items[n], Item::Row(r) if r.id.eq_ignore_ascii_case(id)))
    });
    let next = match pos {
        None if delta >= 0 => 0,
        None => rows.len() - 1,
        Some(p) => (p as i64 + i64::from(delta)).clamp(0, rows.len() as i64 - 1) as usize,
    };
    Some(rows[next])
}

/// Up to two label chips, plus how many more labels there are.
pub fn chips(labels: &[String]) -> (&[String], usize) {
    let shown = labels.len().min(2);
    (&labels[..shown], labels.len() - shown)
}

/// The parsed quick-create line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickCreate {
    pub title: String,
    pub labels: Vec<String>,
    pub priority: Option<Priority>,
}

/// Parses `Fix login #auth !high`: words starting with `#` are labels, a word `!<priority>`
/// (urgent, high, medium, low) sets the priority (the last one wins); the rest is the title with
/// single spaces. Returns `None` when no title is left.
pub fn parse_quick_create(text: &str) -> Option<QuickCreate> {
    let mut title: Vec<&str> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut priority = None;
    for word in text.split_whitespace() {
        if let Some(label) = word
            .strip_prefix('#')
            .filter(|l| !l.is_empty() && !l.contains('#'))
        {
            if !labels.iter().any(|l| l.eq_ignore_ascii_case(label)) {
                labels.push(label.to_owned());
            }
        } else if let Some(p) = word
            .strip_prefix('!')
            .and_then(|p| Priority::parse(&p.to_ascii_lowercase()))
        {
            priority = Some(p);
        } else {
            title.push(word);
        }
    }
    if title.is_empty() {
        return None;
    }
    Some(QuickCreate {
        title: title.join(" "),
        labels,
        priority,
    })
}

/// `YYYY-MM-DD HH:MM UTC` for unix seconds.
pub fn format_unix(secs: i64) -> String {
    time_like::Stamp(secs).to_string()
}

/// Sessions bound to `id`, newest first.
pub fn sessions_for<'a>(sessions: &'a [SessionRecord], id: &str) -> Vec<&'a SessionRecord> {
    let mut v: Vec<&SessionRecord> = sessions
        .iter()
        .filter(|s| matches!(&s.binding, Binding::Ticket(b) if b.eq_ignore_ascii_case(id)))
        .collect();
    v.sort_by_key(|s| std::cmp::Reverse(s.started_at));
    v
}

/// How many of the newest Sessions' folders the repository picker looks at.
const RECENT_SESSIONS: usize = 20;

/// What the repository picker offers, as (shown, value written to `repo`): the repositories of
/// Settings, then pinned folders, then the folders of recent Sessions. A folder that Settings
/// names is offered by that name only, and by its path when two repositories share the name.
/// Kiln's own worktrees under `data` are left out.
pub fn repo_choices(
    repos: &[Repo],
    pinned: &[PathBuf],
    sessions: &[SessionRecord],
    data: &Path,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = repos
        .iter()
        .map(|r| {
            let name = repo_name(r);
            let value = if repos.iter().filter(|o| repo_name(o) == name).count() > 1 {
                r.path.display().to_string()
            } else {
                name
            };
            (value.clone(), value)
        })
        .collect();
    let mut recent: Vec<&SessionRecord> = sessions.iter().collect();
    recent.sort_by_key(|s| std::cmp::Reverse(s.started_at));
    let folders = pinned.iter().map(PathBuf::as_path).chain(
        recent
            .iter()
            .map(|s| Path::new(&s.cwd))
            .take(RECENT_SESSIONS),
    );
    for folder in folders {
        if folder.as_os_str().is_empty()
            || folder.starts_with(data)
            || repos.iter().any(|r| r.path == *folder)
        {
            continue;
        }
        let value = folder.display().to_string();
        if !out.iter().any(|(_, v)| *v == value) {
            out.push((value.clone(), value));
        }
    }
    out
}

/// Relations of one Ticket for the detail view, from the snapshot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Relations {
    pub blocked_by: Vec<String>,
    pub children: Vec<String>,
}

pub fn relations(s: &Snapshot, id: &TicketId) -> Relations {
    let mut r = Relations::default();
    for (from, to) in &s.edges {
        if to == id {
            r.blocked_by.push(from.to_string());
        }
    }
    for t in &s.tickets {
        if t.parent.as_ref() == Some(id) {
            r.children.push(t.id.to_string());
        }
    }
    r.blocked_by.sort();
    r.blocked_by.dedup();
    r.children.sort();
    r
}

mod time_like {
    //! Formatting of unix timestamps without pulling in a time-formatting dependency.

    use std::fmt;

    pub struct Stamp(pub i64);

    impl fmt::Display for Stamp {
        /// At `let z = days + 719_468;`: Civil-from-days (Howard Hinnant).
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            let days = self.0.div_euclid(86_400);
            let secs = self.0.rem_euclid(86_400);
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z.rem_euclid(146_097);
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = yoe + era * 400 + i64::from(m <= 2);
            write!(
                f,
                "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
                secs / 3600,
                secs % 3600 / 60
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::session::SessionId;
    use kiln_core::time::OffsetDateTime;

    const NOW: i64 = 1_800_000_000;

    fn at(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(secs).unwrap()
    }

    fn t(id: &str, state: State) -> IndexedTicket {
        IndexedTicket {
            id: TicketId::parse(id).unwrap(),
            title: format!("Title {id}"),
            state,
            priority: None,
            labels: Vec::new(),
            parent: None,
            created: at(NOW - 100 * DAY),
            updated: at(NOW - 100 * DAY),
            closed: None,
            path: format!("{id}.md").into(),
        }
    }

    fn opts(filter: &str) -> BuildOptions<'_> {
        BuildOptions {
            filter,
            retention_days: 30,
            show_all_done: false,
            now: NOW,
        }
    }

    fn ids(rows: &[Row]) -> Vec<(&str, u8)> {
        rows.iter().map(|r| (r.id.as_str(), r.depth)).collect()
    }

    fn id(s: &str) -> TicketId {
        TicketId::parse(s).unwrap()
    }

    #[test]
    fn picker_offers_repositories_then_pinned_and_recent_folders() {
        let data = Path::new("data");
        let repos = [
            Repo {
                name: "web".into(),
                path: "src/web-app".into(),
                ..Repo::default()
            },
            Repo {
                path: "src/tool".into(),
                ..Repo::default()
            },
        ];
        let pinned = [PathBuf::from("src/web-app"), PathBuf::from("src/notes")];
        let used = |cwd: &str, when: i64| {
            let mut s = session(Binding::Scratch, SessionState::Ended);
            s.cwd = cwd.into();
            s.started_at = at(when);
            s
        };
        let sessions = [
            used("src/old", NOW - 2),
            used("src/notes", NOW),
            used("data/worktrees/web/kiln-1", NOW),
            used("", NOW),
            used("src/new", NOW - 1),
        ];
        let got = repo_choices(&repos, &pinned, &sessions, data);
        let values: Vec<&str> = got.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(values, ["web", "tool", "src/notes", "src/new", "src/old"]);
    }

    #[test]
    fn repositories_that_share_a_name_are_offered_by_path() {
        let repo = |path: &str| Repo {
            path: path.into(),
            ..Repo::default()
        };
        let repos = [repo("one/web"), repo("two/web"), repo("src/tool")];
        let got = repo_choices(&repos, &[], &[], Path::new("data"));
        let values: Vec<&str> = got.iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(values, ["one/web", "two/web", "tool"]);
    }

    #[test]
    fn groups_todo_in_progress_done_with_badges_in_todo() {
        let mut done = t("kiln-4", State::Done);
        done.closed = Some(at(NOW - DAY));
        let s = Snapshot {
            tickets: vec![
                t("kiln-1", State::NotStarted),
                t("kiln-2", State::NotStarted),
                t("kiln-3", State::InProgress),
                done,
            ],
            edges: vec![(id("kiln-1"), id("kiln-2"))],
            sessions: Vec::new(),
        };
        let g = build(&s, &opts(""));
        assert_eq!(ids(&g.todo), [("kiln-1", 0), ("kiln-2", 0)]);
        assert_eq!(g.todo[0].badge(), Some(Badge::Ready));
        assert_eq!(g.todo[1].badge(), Some(Badge::Blocked));
        assert_eq!(g.todo[1].blocked_by, ["kiln-1"]);
        assert_eq!(g.in_progress[0].badge(), None);
        assert_eq!(ids(&g.in_progress), [("kiln-3", 0)]);
        assert_eq!(ids(&g.done), [("kiln-4", 0)]);
    }

    #[test]
    fn done_blocker_unblocks_and_missing_blocker_is_ignored() {
        let mut b = t("kiln-1", State::Done);
        b.closed = Some(at(NOW));
        let s = Snapshot {
            tickets: vec![
                b,
                t("kiln-2", State::NotStarted),
                t("kiln-3", State::NotStarted),
            ],
            edges: vec![(id("kiln-1"), id("kiln-2")), (id("kiln-9"), id("kiln-3"))],
            sessions: Vec::new(),
        };
        let g = build(&s, &opts(""));
        assert_eq!(ids(&g.todo), [("kiln-2", 0), ("kiln-3", 0)]);
        assert!(g.todo.iter().all(|r| r.badge() == Some(Badge::Ready)));
    }

    #[test]
    fn done_retention_hides_old_and_show_all_reveals() {
        let mut new = t("kiln-1", State::Done);
        new.closed = Some(at(NOW - 29 * DAY));
        let mut old = t("kiln-2", State::Done);
        old.closed = Some(at(NOW - 31 * DAY));
        let mut no_closed = t("kiln-3", State::Done);
        no_closed.updated = at(NOW - 2 * DAY);
        let s = Snapshot {
            tickets: vec![new, old, no_closed],
            ..Snapshot::default()
        };
        let g = build(&s, &opts(""));
        assert_eq!(ids(&g.done), [("kiln-3", 0), ("kiln-1", 0)]);
        assert_eq!(g.hidden_done, 1);
        let all = build(
            &s,
            &BuildOptions {
                show_all_done: true,
                ..opts("")
            },
        );
        assert_eq!(all.done.len(), 3);
        assert_eq!(all.hidden_done, 0);
    }

    #[test]
    fn children_follow_parent_and_orphans_stay_top_level() {
        let mut c2 = t("kiln-1.2", State::NotStarted);
        c2.parent = Some(id("kiln-1"));
        let mut c1 = t("kiln-1.1", State::NotStarted);
        c1.parent = Some(id("kiln-1"));
        let mut g1 = t("kiln-1.1.1", State::NotStarted);
        g1.parent = Some(id("kiln-1.1"));
        let mut urgent = t("kiln-3", State::NotStarted);
        urgent.priority = Some(Priority::Urgent);
        let mut orphan = t("kiln-5.1", State::NotStarted);
        orphan.parent = Some(id("kiln-5"));
        let s = Snapshot {
            tickets: vec![
                t("kiln-2", State::NotStarted),
                c2,
                t("kiln-1", State::NotStarted),
                urgent,
                c1,
                g1,
                orphan,
            ],
            ..Snapshot::default()
        };
        let g = build(&s, &opts(""));
        assert_eq!(
            ids(&g.todo),
            [
                ("kiln-3", 0),
                ("kiln-1", 0),
                ("kiln-1.1", 1),
                ("kiln-1.1.1", 2),
                ("kiln-1.2", 1),
                ("kiln-2", 0),
                ("kiln-5.1", 0),
            ]
        );
    }

    #[test]
    fn filter_matches_id_title_and_labels() {
        let mut a = t("kiln-1", State::NotStarted);
        a.labels = vec!["Auth".into()];
        let mut b = t("kiln-2", State::NotStarted);
        b.title = "Fix LOGIN".into();
        let s = Snapshot {
            tickets: vec![a, b, t("kiln-33", State::NotStarted)],
            ..Snapshot::default()
        };
        let by = |f: &str| {
            build(&s, &opts(f))
                .todo
                .iter()
                .map(|r| r.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(by("auth"), ["kiln-1"]);
        assert_eq!(by("login"), ["kiln-2"]);
        assert_eq!(by("KILN-3"), ["kiln-33"]);
        assert_eq!(by("  "), ["kiln-1", "kiln-2", "kiln-33"]);
        assert!(by("zzz").is_empty());
    }

    fn session(binding: Binding, state: SessionState) -> SessionRecord {
        SessionRecord {
            id: SessionId::generate().as_str().to_owned(),
            state,
            binding,
            workspace: String::new(),
            cwd: String::new(),
            agent: String::new(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: at(NOW),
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

    #[test]
    fn running_dot_only_for_unended_ticket_sessions() {
        let s = Snapshot {
            tickets: vec![
                t("kiln-1", State::InProgress),
                t("kiln-2", State::InProgress),
                t("kiln-3", State::InProgress),
            ],
            sessions: vec![
                session(Binding::Ticket("KILN-1".into()), SessionState::Running),
                session(Binding::Ticket("kiln-2".into()), SessionState::Ended),
                session(Binding::Scratch, SessionState::Running),
            ],
            ..Snapshot::default()
        };
        let g = build(&s, &opts(""));
        let dots: Vec<bool> = g.in_progress.iter().map(|r| r.running).collect();
        assert_eq!(dots, [true, false, false]);
    }

    #[test]
    fn flatten_collapses_and_offers_show_all() {
        let mut old = t("kiln-9", State::Done);
        old.closed = Some(at(NOW - 90 * DAY));
        let s = Snapshot {
            tickets: vec![
                t("kiln-1", State::NotStarted),
                t("kiln-2", State::NotStarted),
                old,
            ],
            edges: vec![(id("kiln-1"), id("kiln-2"))],
            ..Snapshot::default()
        };
        let g = build(&s, &opts(""));
        let collapsed: HashSet<Group> = [Group::Todo].into();
        let items = flatten(&g, &collapsed, false);
        let kinds: Vec<String> = items
            .iter()
            .map(|i| match i {
                Item::Header {
                    group,
                    count,
                    hidden,
                    ..
                } => format!("{}:{count}:{hidden}", group.title()),
                Item::Row(r) => r.id.clone(),
            })
            .collect();
        assert_eq!(kinds, ["Todo:2:0", "Done:0:1"]);
    }

    #[test]
    fn selection_moves_over_rows_only_and_clamps() {
        let s = Snapshot {
            tickets: vec![
                t("kiln-1", State::NotStarted),
                t("kiln-2", State::InProgress),
            ],
            ..Snapshot::default()
        };
        let items = flatten(&build(&s, &opts("")), &HashSet::new(), false);
        assert_eq!(move_selection(&items, None, 1), Some(1));
        assert_eq!(move_selection(&items, None, -1), Some(3));
        assert_eq!(move_selection(&items, Some("KILN-1"), 1), Some(3));
        assert_eq!(move_selection(&items, Some("kiln-2"), 1), Some(3));
        assert_eq!(move_selection(&items, Some("kiln-1"), -1), Some(1));
        assert_eq!(move_selection(&[], None, 1), None);
    }

    #[test]
    fn chips_cap_at_two_with_overflow_count() {
        let l = |n: usize| (0..n).map(|i| format!("l{i}")).collect::<Vec<_>>();
        assert_eq!(chips(&l(0)).1, 0);
        assert_eq!(chips(&l(2)), (&l(2)[..], 0));
        let three = l(3);
        let (shown, more) = chips(&three);
        assert_eq!((shown.len(), more), (2, 1));
    }

    /// At `let q = parse_quick_create("Wow !great # …`: Unknown tokens stay in the title; a lone #
    /// is not a label.
    #[test]
    fn quick_create_tokens() {
        let q = parse_quick_create("Fix login #auth !high").unwrap();
        assert_eq!(q.title, "Fix login");
        assert_eq!(q.labels, ["auth"]);
        assert_eq!(q.priority, Some(Priority::High));

        let q = parse_quick_create("  #a  Do   it #b #A !Urgent !low ").unwrap();
        assert_eq!(q.title, "Do it");
        assert_eq!(q.labels, ["a", "b"]);
        assert_eq!(q.priority, Some(Priority::Low));

        let q = parse_quick_create("Wow !great # now").unwrap();
        assert_eq!(q.title, "Wow !great # now");
        assert!(q.labels.is_empty() && q.priority.is_none());

        assert_eq!(parse_quick_create("   "), None);
        assert_eq!(parse_quick_create("#only !high"), None);
    }

    #[test]
    fn relations_and_sessions_for() {
        let mut child = t("kiln-1.1", State::NotStarted);
        child.parent = Some(id("kiln-1"));
        let s = Snapshot {
            tickets: vec![
                t("kiln-1", State::NotStarted),
                child,
                t("kiln-2", State::NotStarted),
            ],
            edges: vec![(id("kiln-2"), id("kiln-1"))],
            sessions: vec![
                session(Binding::Ticket("kiln-1".into()), SessionState::Ended),
                session(Binding::Ticket("kiln-2".into()), SessionState::Ended),
            ],
        };
        let r = relations(&s, &id("kiln-1"));
        assert_eq!(r.blocked_by, ["kiln-2"]);
        assert_eq!(r.children, ["kiln-1.1"]);
        assert_eq!(sessions_for(&s.sessions, "KILN-1").len(), 1);
    }

    #[test]
    fn unix_time_formats() {
        assert_eq!(format_unix(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_unix(1_798_000_000), "2026-12-23 04:26 UTC");
    }

    #[test]
    fn two_thousand_tickets_group_quickly() {
        let tickets = (1..=2000)
            .map(|n| {
                t(
                    &format!("kiln-{n}"),
                    if n % 3 == 0 {
                        State::InProgress
                    } else {
                        State::NotStarted
                    },
                )
            })
            .collect();
        let s = Snapshot {
            tickets,
            ..Snapshot::default()
        };
        let start = std::time::Instant::now();
        let g = build(&s, &opts(""));
        assert_eq!(g.todo.len() + g.in_progress.len(), 2000);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
}
