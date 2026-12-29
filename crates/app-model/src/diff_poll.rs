//! The diff sidebar's background poll (17.2): which worktrees the focused Session's Claude edited
//! in, and what each one shows. Runs git and reads event logs, so only ever off the UI thread. No
//! GPUI here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use kiln_core::events;
use kiln_core::git::patch::{self, FilePatch};
use kiln_core::repos::{self, ChangedFile, Commit, Ends, PrBases, Selection, Worktrees};
use kiln_core::review::{self, ReviewStore, Run};
use kiln_core::session::SessionRecord;
use kiln_core::terminal::{TerminalId, TerminalService};

/// Lines of context around each change in an unfolded file.
const CONTEXT: u32 = 3;

/// One repository as the sidebar shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoView {
    pub root: PathBuf,
    /// The changed files more than one live Session edited, by path in the repository.
    pub editors: HashMap<String, Vec<String>>,
    pub shared: bool,
    /// The open terminals whose Sessions edited here.
    pub users: Vec<TerminalId>,
    pub branch: Option<String>,
    /// The ref the commit list is measured against.
    pub base: Option<String>,
    /// The commits on the branch that are not on the base, newest first.
    pub commits: Vec<Commit>,
    /// What `files` shows; a selection of commits that are gone falls back to all.
    pub selection: Selection,
    pub ends: Ends,
    pub files: Vec<ChangedFile>,
    /// The unfolded files' patches by path.
    pub patches: HashMap<String, Result<FilePatch, String>>,
    /// The latest review of this repository run by this process.
    pub review: Option<ReviewRun>,
}

/// A review run as the repository shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRun {
    /// "running", "2 findings", "no findings", "failed", ...
    pub status: String,
    /// The reviewer's terminal, when this process still has it.
    pub terminal: Option<u64>,
}

pub fn review_status(
    run: &Run,
    now: kiln_core::time::OffsetDateTime,
    alive: impl Fn(u64) -> bool,
) -> ReviewRun {
    use kiln_core::review::store::Status;
    let status = match &run.finished {
        None if run.is_running(now, std::time::Duration::from_secs(3600)) => "running".to_owned(),
        None => "interrupted".to_owned(),
        Some(f) => match f.status {
            Status::Ok if f.findings == 0 => "no findings".to_owned(),
            Status::Ok if f.findings == 1 => "1 finding".to_owned(),
            Status::Ok => format!("{} findings", f.findings),
            Status::Invalid => "no valid findings".to_owned(),
            Status::Failed => "failed".to_owned(),
            Status::Timeout => "timed out".to_owned(),
        },
    };
    ReviewRun {
        status,
        terminal: run.started.terminal.filter(|t| alive(*t)),
    }
}

/// What the poll keeps between runs. It moves into the job and back, so runs never overlap.
#[derive(Debug, Default)]
pub struct PollState {
    pub worktrees: Worktrees,
    /// How far each Session's event log has been read.
    offsets: HashMap<String, u64>,
    /// The Sessions (by ID) of the last focused terminal that ran an agent: a shell or a File
    /// tab in front leaves them.
    shown: Vec<String>,
    /// `shown` as of the last run with the sidebar open: empty while it is closed.
    opened: Vec<String>,
    /// Kiln hears nothing about what the shown agent edits.
    untracked: bool,
}

impl PollState {
    /// Why nothing is listed.
    pub fn empty_text(&self) -> &'static str {
        if self.shown.is_empty() {
            "A Session's changes appear here once its Claude edits in a git repository."
        } else if self.untracked {
            "Kiln cannot track this Session's edits."
        } else {
            "No worktree with edits from this Session."
        }
    }

    fn follow(&mut self, focused: Option<TerminalId>, sessions: &[SessionRecord]) {
        let own = std::process::id();
        let of = |terminal: Option<u64>| {
            sessions
                .iter()
                .filter(move |s| s.pid == Some(own) && s.terminal == terminal)
        };
        if let Some(focused) = focused
            && of(Some(focused.0)).next().is_some()
        {
            self.shown = of(Some(focused.0)).map(|s| s.id.clone()).collect();
        }
        let mut shown = sessions
            .iter()
            .filter(|s| self.shown.contains(&s.id))
            .peekable();
        let now = kiln_core::time::OffsetDateTime::now_utc();
        self.untracked = shown.peek().is_some()
            && !shown.any(|s| {
                let running = (now - s.started_at).try_into().unwrap_or_default();
                repos::edits_tracked(&s.agent, s.events, running)
            });
    }
}

pub struct PollInput {
    /// Files (absolute) more than one live Session edited, with those Sessions.
    pub shared_files: Vec<(String, Vec<String>)>,
    pub terminals: TerminalService,
    /// The terminals that have a tab.
    pub ids: Vec<TerminalId>,
    pub sessions: Vec<SessionRecord>,
    /// The terminal in front, if one is.
    pub focused: Option<TerminalId>,
    pub events_dir: PathBuf,
    pub reviews_file: PathBuf,
    /// False while the sidebar is closed: worktrees are still listed, their changes not read.
    pub open: bool,
    pub selections: HashMap<PathBuf, Selection>,
    pub unfolded: HashSet<(PathBuf, String)>,
    pub pr_bases: Arc<Mutex<PrBases>>,
}

/// Lists the worktrees named by each Session's new log lines.
///
/// At `if s.pid != Some(own) || !ids.contains(&terminal)`: Terminal numbers of another Kiln process
/// mean other terminals.
///
/// At `let Ok(tail) = events::read_from(&log, offset) …`: An unreadable log is tried again from the
/// same place next time.
fn read_logs(
    state: &mut PollState,
    sessions: &[SessionRecord],
    ids: &HashSet<TerminalId>,
    events_dir: &Path,
) {
    let own = std::process::id();
    for s in sessions {
        let Some(terminal) = s.terminal.map(TerminalId) else {
            continue;
        };
        if s.pid != Some(own) || !ids.contains(&terminal) {
            continue;
        }
        let offset = state.offsets.get(&s.id).copied().unwrap_or(0);
        let log = events_dir.join(format!("{}.jsonl", s.id));
        let Ok(tail) = events::read_from(&log, offset) else {
            continue;
        };
        state.worktrees.read(&s.id, terminal, &log, &tail.records);
        state.offsets.insert(s.id.clone(), tail.next_offset);
    }
}

/// Those of `shared_files` inside `root`, by path in it. Both sides are resolved, as git and a
/// Session can name one folder differently (links, short names).
///
/// At `let file = …`: The folder, not the file: a deleted file still has its row.
fn editors_in(root: &Path, shared_files: &[(String, Vec<String>)]) -> HashMap<String, Vec<String>> {
    if shared_files.is_empty() {
        return HashMap::new();
    }
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let root = real(root);
    shared_files
        .iter()
        .filter_map(|(file, sessions)| {
            let file = Path::new(file);
            let file = real(file.parent()?).join(file.file_name()?);
            let inside = file.strip_prefix(&root).ok()?;
            let inside = inside.to_string_lossy().replace('\\', "/");
            Some((inside, sessions.clone()))
        })
        .collect()
}

fn repo_view(input: &PollInput, root: PathBuf, shared: bool) -> kiln_core::Result<RepoView> {
    let branch = repos::current_branch(&root);
    let pr = branch.as_deref().and_then(|b| {
        input
            .pr_bases
            .lock()
            .ok()
            .and_then(|p| p.get(&root, b).map(str::to_owned))
    });
    let base = repos::base_ref(&root, pr.as_deref());
    let commits = match &base {
        Some(b) => repos::branch_commits(&root, b)?,
        None => Vec::new(),
    };
    let mut selection = input.selections.get(&root).cloned().unwrap_or_default();
    if let Selection::Commits { newest, oldest } = &selection
        && ![newest, oldest]
            .iter()
            .all(|id| commits.iter().any(|c| c.id == **id))
    {
        selection = Selection::All;
    }
    // Without a commit the base lacks, all changes are the uncommitted ones: no merge base to ask.
    let measured = base.as_deref().filter(|_| !commits.is_empty());
    let ends = repos::ends(&root, measured, &selection)?;
    let files = repos::files(&root, &ends)?;
    let patches = files
        .iter()
        .filter(|f| {
            input
                .unfolded
                .contains(&(root.clone(), f.change.path.clone()))
        })
        .map(|f| {
            let parsed = repos::patch(&root, &ends, f, CONTEXT)
                .map(|text| patch::parse(&text))
                .map_err(|e| e.to_string());
            (f.change.path.clone(), parsed)
        })
        .collect();
    let editors = editors_in(&root, &input.shared_files);
    Ok(RepoView {
        editors,
        users: Vec::new(),
        root,
        shared,
        branch,
        base,
        commits,
        selection,
        ends,
        files,
        patches,
        review: None,
    })
}

/// One run. The repositories are `None` while the sidebar is closed.
///
/// At `let reviewers: HashSet<u64> = runs`: A reviewer's terminal is not a Session, even when its
/// output is opened as a tab.
///
/// At `.filter_map(|(root, shared)|`: A repository git cannot read is left out.
pub fn poll(mut state: PollState, input: &PollInput) -> (PollState, Option<Vec<RepoView>>) {
    let runs = ReviewStore::new(&input.reviews_file)
        .load()
        .unwrap_or_default();
    let own = std::process::id();
    let reviewers: HashSet<u64> = runs
        .iter()
        .filter(|r| r.started.pid == own)
        .filter_map(|r| r.started.terminal)
        .collect();
    let ids: Vec<TerminalId> = input
        .ids
        .iter()
        .copied()
        .filter(|id| !reviewers.contains(&id.0))
        .collect();
    let set = ids.iter().copied().collect();
    read_logs(&mut state, &input.sessions, &set, &input.events_dir);
    state.follow(input.focused, &input.sessions);
    // Opening a Session's diff also looks at the turn it is still in.
    let opened = if input.open {
        state.shown.clone()
    } else {
        Vec::new()
    };
    for id in opened.iter().filter(|id| !state.opened.contains(id)) {
        let log = input.events_dir.join(format!("{id}.jsonl"));
        state.worktrees.compare_open(id, &log);
    }
    state.opened = opened;
    if !input.open {
        return (state, None);
    }
    let now = kiln_core::time::OffsetDateTime::now_utc();
    let views = state
        .worktrees
        .of(&state.shown)
        .into_iter()
        .filter_map(|(root, shared)| {
            let mut view = repo_view(input, root, shared).ok()?;
            view.users = state.worktrees.users(&view.root);
            view.users.retain(|t| set.contains(t));
            let path = view.root.to_string_lossy();
            view.review = runs
                .iter()
                .rev()
                .find(|r| r.started.pid == own && r.started.repo == path)
                .map(|r| review_status(r, now, |t| input.terminals.get(TerminalId(t)).is_some()));
            Some(view)
        })
        .collect();
    (state, Some(views))
}

/// The Session a review of a repository belongs to: of those running in a terminal that worked
/// there, the focused one, else the most recently started.
///
/// At `let latest = |it: &mut dyn Iterator<Item = &'a …`: A terminal can have had several agents;
/// the latest one is the one in it now.
pub fn review_session<'a>(
    sessions: &'a [SessionRecord],
    users: &[TerminalId],
    focused: Option<TerminalId>,
    own_pid: u32,
) -> Option<&'a SessionRecord> {
    let candidates = || {
        sessions.iter().filter(move |s| {
            s.pid == Some(own_pid) && s.terminal.is_some_and(|t| users.contains(&TerminalId(t)))
        })
    };
    let latest = |it: &mut dyn Iterator<Item = &'a SessionRecord>| it.max_by_key(|s| s.started_at);
    latest(&mut candidates().filter(|s| s.terminal.map(TerminalId) == focused))
        .or_else(|| latest(&mut candidates()))
}

/// What the reviewer is told it is looking at.
pub fn review_label(view: &RepoView) -> String {
    let branch = view.branch.as_deref().unwrap_or("a detached HEAD");
    match &view.selection {
        Selection::Uncommitted => format!("the uncommitted changes on {branch}"),
        Selection::All => format!("all changes on {branch}, committed and uncommitted"),
        Selection::Commits { newest, oldest } if newest == oldest => {
            format!("one commit on {branch}")
        }
        Selection::Commits { .. } => format!("a range of commits on {branch}"),
    }
}

/// The background part of "Review": runs the reviewer on `view`'s range to the end and says what
/// came of it.
///
/// At `let session = session.filter(|s| …`: A Session the index does not have yet still gets its
/// review.
pub fn run_review(
    ws: &kiln_core::Workspace,
    env: review::Env,
    view: &RepoView,
    session: Option<String>,
) -> Result<String, String> {
    use kiln_core::review::store::Status;
    let e = |e: kiln_core::Error| e.to_string();
    let index = kiln_core::index::Index::open(ws, &env.dirs).map_err(e)?;
    let diff = repos::review_diff(&view.root, &view.ends).map_err(e)?;
    let session = session.filter(|s| index.session(s).is_ok());
    let req = review::range_request(&index, ws, diff, review_label(view), session.as_deref())
        .map_err(e)?;
    let out = review::review(&env, &req).map_err(e)?;
    Ok(match out.status {
        Status::Ok if out.findings == 0 => "Review finished: no findings.".to_owned(),
        Status::Ok => format!(
            "Review finished: {} finding(s), {} new card(s).",
            out.findings,
            out.cards.len()
        ),
        Status::Invalid => "Review finished without valid findings (see the card).".into(),
        Status::Failed => format!("Review failed: {}.", out.error.unwrap_or_default()),
        Status::Timeout => "Review timed out.".into(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use kiln_core::session::{Binding, SessionState};
    use kiln_core::time::{Duration, OffsetDateTime};

    pub(crate) fn record(id: &str, terminal: u64, pid: u32, minute: i64) -> SessionRecord {
        SessionRecord {
            id: id.to_owned(),
            state: SessionState::Running,
            binding: Binding::Scratch,
            workspace: "/ws".into(),
            cwd: "/repo".into(),
            agent: "agent".into(),
            branch: None,
            terminal: Some(terminal),
            pid: Some(pid),
            started_at: OffsetDateTime::UNIX_EPOCH + Duration::minutes(minute),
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
    fn a_review_goes_to_the_focused_session_that_works_in_the_repo() {
        let sessions = vec![
            record("old", 1, 7, 1),
            record("new", 2, 7, 2),
            record("elsewhere", 3, 7, 3),
            record("foreign", 1, 8, 4),
        ];
        let users = [TerminalId(1), TerminalId(2)];
        let pick = |focused| review_session(&sessions, &users, focused, 7).map(|s| s.id.as_str());
        assert_eq!(pick(Some(TerminalId(1))), Some("old"));
        assert_eq!(pick(Some(TerminalId(3))), Some("new"));
        assert_eq!(pick(None), Some("new"));
        assert_eq!(review_session(&sessions, &[], None, 7), None);
    }

    /// A repository `name` and the Sessions 1, 2 and 3 in terminals of those numbers: 1 edited
    /// in `a`, 2 in `b` and only ran a command in `a`, 3 edited nowhere.
    fn three_sessions(tmp: &Path) -> (Vec<SessionRecord>, PathBuf, PathBuf, PathBuf) {
        let repo = |name: &str| {
            let dir = tmp.join(name);
            std::fs::create_dir(&dir).unwrap();
            let ok = std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&dir)
                .status()
                .unwrap()
                .success();
            assert!(ok);
            dir.canonicalize().unwrap()
        };
        let (a, b) = (repo("a"), repo("b"));
        let logs = tmp.join("logs");
        std::fs::create_dir(&logs).unwrap();
        let line = |session: &str, tool: &str, dir: &Path| {
            let line = serde_json::json!({
                "v": 1, "ts": "2026-01-01T00:00:00Z", "session": session,
                "payload": {"hook_event_name": "PostToolUse", "tool_name": tool,
                    "cwd": dir, "tool_input": {"file_path": dir.join("f")}},
            });
            format!("{line}\n")
        };
        std::fs::write(logs.join("1.jsonl"), line("1", "Write", &tmp.join("a"))).unwrap();
        let two = line("2", "Edit", &tmp.join("b")) + &line("2", "Bash", &tmp.join("a"));
        std::fs::write(logs.join("2.jsonl"), two).unwrap();
        std::fs::write(logs.join("3.jsonl"), line("3", "Read", &tmp.join("a"))).unwrap();
        let own = std::process::id();
        let sessions = (1..=3)
            .map(|n| SessionRecord {
                agent: "claude".into(),
                events: 1,
                ..record(&n.to_string(), n, own, 0)
            })
            .collect();
        (sessions, logs, a, b)
    }

    #[test]
    fn the_diff_follows_the_focused_sessions_own_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut sessions, logs, a, b) = three_sessions(tmp.path());
        let ids = (1..=4).map(TerminalId).collect();
        let mut state = PollState::default();
        read_logs(&mut state, &sessions, &ids, &logs);
        let shown = |state: &mut PollState, sessions: &[SessionRecord], focused: u64| {
            state.follow(Some(TerminalId(focused)), sessions);
            let of = state.worktrees.of(&state.shown);
            of.into_iter().map(|(root, _)| root).collect::<Vec<_>>()
        };
        // Git's roots carry no verbatim prefix on Windows.
        let same = |found: Vec<PathBuf>, want: &Path| {
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].canonicalize().unwrap(), want);
        };
        assert!(state.empty_text().contains("appear here"));
        same(shown(&mut state, &sessions, 2), &b);
        // A shell or a File tab in front keeps the last Session's diff.
        same(shown(&mut state, &sessions, 4), &b);
        state.follow(None, &sessions);
        same(shown(&mut state, &sessions, 4), &b);
        same(shown(&mut state, &sessions, 1), &a);
        assert!(shown(&mut state, &sessions, 3).is_empty());
        assert_eq!(
            state.empty_text(),
            "No worktree with edits from this Session."
        );
        // Claude with its hooks off reports nothing: silent after its start, it says so.
        sessions[2].events = 0;
        for (agent, started_at) in [
            ("claude", OffsetDateTime::UNIX_EPOCH),
            ("other-agent", OffsetDateTime::now_utc()),
        ] {
            sessions[2].agent = agent.into();
            sessions[2].started_at = started_at;
            assert!(shown(&mut state, &sessions, 3).is_empty());
            assert_eq!(
                state.empty_text(),
                "Kiln cannot track this Session's edits."
            );
        }
    }

    #[test]
    fn a_worktree_opens_on_all_with_the_work_of_closed_sessions() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        std::fs::create_dir(&a).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&a)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        let write = |name: &str, text: &str| std::fs::write(a.join(name), text).unwrap();
        git(&["init", "-q", "-b", "main"]);
        write("changed", "one\n");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        git(&["checkout", "-q", "-b", "work"]);
        // Session 1 commits a file, changes another and closes; Session 3 edits a third.
        write("committed", "one\n");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        write("changed", "two\n");
        write("third", "three\n");

        let logs = tmp.path().join("logs");
        std::fs::create_dir(&logs).unwrap();
        for (session, file) in [("1", "committed"), ("3", "third")] {
            let line = serde_json::json!({
                "v": 1, "ts": "2026-01-01T00:00:00Z", "session": session,
                "payload": {"hook_event_name": "PostToolUse", "tool_name": "Write",
                    "cwd": a, "tool_input": {"file_path": a.join(file)}},
            });
            std::fs::write(logs.join(format!("{session}.jsonl")), format!("{line}\n")).unwrap();
        }
        let own = std::process::id();
        let sessions = [1, 3]
            .map(|n| SessionRecord {
                agent: "claude".into(),
                events: 1,
                ..record(&n.to_string(), n, own, 0)
            })
            .to_vec();
        let input = PollInput {
            shared_files: Vec::new(),
            terminals: TerminalService::new(),
            // Session 1's terminal has no tab anymore.
            ids: vec![TerminalId(3)],
            sessions,
            focused: Some(TerminalId(3)),
            events_dir: logs,
            reviews_file: tmp.path().join("reviews.json"),
            open: true,
            selections: HashMap::new(),
            unfolded: HashSet::new(),
            pr_bases: Arc::default(),
        };
        let (_, views) = poll(PollState::default(), &input);
        let views = views.unwrap();
        let [view] = views.as_slice() else {
            panic!("{views:?}");
        };
        assert_eq!(view.selection, Selection::All);
        assert_eq!(view.commits.len(), 1);
        let files: Vec<&str> = view.files.iter().map(|f| f.change.path.as_str()).collect();
        assert_eq!(files, ["changed", "committed", "third"]);
    }

    #[test]
    fn logs_are_read_from_where_the_last_run_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let (sessions, logs, _, _) = three_sessions(tmp.path());
        let ids = HashSet::from([TerminalId(1)]);
        let mut state = PollState::default();
        read_logs(&mut state, &sessions, &ids, &logs);
        assert_eq!(state.worktrees.of(&["1".to_owned()]).len(), 1);
        // The second read takes in the line the first one wrote, the third nothing.
        read_logs(&mut state, &sessions, &ids, &logs);
        let end = state.offsets["1"];
        read_logs(&mut state, &sessions, &ids, &logs);
        assert_eq!(state.offsets["1"], end);
        let text = std::fs::read_to_string(logs.join("1.jsonl")).unwrap();
        assert_eq!(text.matches("worktree_listed").count(), 1, "{text}");
    }
}
