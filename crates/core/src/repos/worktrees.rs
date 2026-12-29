//! Which worktrees each Session's Claude changed (ADR-0032), from the event log: by its edit
//! tools, or by commands ([`turns`](super::turns)). A worktree is listed once and said so in the
//! Session's log, so the list survives a restart and a resume.
//! Runs git; call it off the UI thread.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::turns::{self, Span, Turn};
use crate::events::{self, Entry, HookEvent, HookKind, KilnEvent, Record, kiln_line};
use crate::git::{clean_path, repo_info};
use crate::terminal::TerminalId;
use crate::time::OffsetDateTime;

/// How long the repository of a folder is believed before git is asked again.
const FOUND_FOR: Duration = Duration::from_secs(60);
const MISSING_FOR: Duration = Duration::from_secs(10);

/// The file an edit tool wrote. Only a call that succeeded counts.
pub(super) fn edited_file(event: &HookEvent) -> Option<PathBuf> {
    let HookKind::PostTool { tool, input, .. } = &event.kind else {
        return None;
    };
    if !matches!(
        tool.as_str(),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit"
    ) {
        return None;
    }
    let raw = ["file_path", "notebook_path"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))?;
    let cwd = event.raw.get("cwd").and_then(Value::as_str).unwrap_or("");
    Some(PathBuf::from(crate::digest::resolve(raw, cwd))).filter(|p| p.is_absolute())
}

/// The listed worktrees of each Session (by its ID).
#[derive(Debug, Default)]
pub struct Worktrees {
    lists: BTreeMap<String, (TerminalId, BTreeSet<PathBuf>)>,
    /// Folders already looked up, so the same one does not run git on every edit.
    folders: HashMap<PathBuf, (Instant, Option<PathBuf>)>,
    /// The turn of each Session that ran a command and has not ended.
    turns: HashMap<String, Turn>,
}

impl Worktrees {
    /// Takes in new records of the Session's log `log`, and writes there each worktree listed
    /// for the first time. A Session that resumes a conversation takes over its list.
    pub fn read(&mut self, session: &str, terminal: TerminalId, log: &Path, records: &[Record]) {
        self.take(session, terminal, log, true, records);
        for rec in records {
            if let Entry::Kiln(KilnEvent::SessionStarted {
                resumed_from: Some(conversation),
                ..
            }) = &rec.entry
            {
                for root in listed_before(log, conversation) {
                    self.list(session, Some(log), root);
                }
            }
        }
    }

    /// Looks at the turn the Session is in, as when the diff is opened.
    pub fn compare_open(&mut self, session: &str, log: &Path) {
        let Some(turn) = self.turns.get(session) else {
            return;
        };
        let span = turn.span(OffsetDateTime::now_utc());
        self.compare(session, log, true, &[span]);
    }

    /// Without `write`, `log` is only where the other logs are found.
    ///
    /// At `.filter(|d| d.is_dir())`: An edit whose folder is gone is left out, not credited to a
    /// folder above it: that would turn a removed nested worktree into its main checkout.
    fn take(
        &mut self,
        session: &str,
        terminal: TerminalId,
        log: &Path,
        write: bool,
        records: &[Record],
    ) {
        let entry = self.lists.entry(session.to_owned());
        let (at, list) = entry.or_insert_with(|| (terminal, BTreeSet::new()));
        *at = terminal;
        // What the log already says comes first, so that it is not written again.
        for rec in records {
            if let Entry::Kiln(KilnEvent::WorktreeListed { root }) = &rec.entry {
                list.insert(clean_path(root));
            }
        }
        let folders: BTreeSet<PathBuf> = records
            .iter()
            .filter_map(|r| match &r.entry {
                Entry::Hook(h) => edited_file(h),
                Entry::Kiln(_) => None,
            })
            .filter_map(|f| f.parent().map(Path::to_path_buf))
            .filter(|d| d.is_dir())
            .collect();
        for dir in folders {
            if let Some(root) = self.root_of(&dir) {
                self.list(session, write.then_some(log), root);
            }
        }
        let mut open = self.turns.remove(session);
        let spans: Vec<Span> = records
            .iter()
            .filter_map(|r| turns::take(&mut open, r))
            .collect();
        if let Some(turn) = open {
            self.turns.insert(session.to_owned(), turn);
        }
        self.compare(session, log, write, &spans);
    }

    /// Lists the worktrees commands ran in that changed within a span. Each worktree not listed
    /// yet is looked at once, however many spans ran a command in it.
    fn compare(&mut self, session: &str, log: &Path, write: bool, spans: &[Span]) {
        let mut roots: BTreeMap<PathBuf, Vec<RangeInclusive<OffsetDateTime>>> = BTreeMap::new();
        for span in spans {
            // Each worktree's window starts at the first command in any folder of it.
            let mut found: BTreeMap<PathBuf, OffsetDateTime> = BTreeMap::new();
            for (dir, &from) in span.dirs.iter().filter(|(d, _)| d.is_dir()) {
                if let Some(root) = self.root_of(dir) {
                    let first = found.entry(root).or_insert(from);
                    *first = from.min(*first);
                }
            }
            for (root, from) in found {
                roots.entry(root).or_default().push(from..=span.to);
            }
        }
        for (root, spans) in roots {
            let listed = self.lists.get(session).is_some_and(|l| l.1.contains(&root));
            if !listed && turns::changed(&root, log, &spans) {
                self.list(session, write.then_some(log), root);
            }
        }
    }

    /// Lists `root` for the Session, however it was found.
    fn list(&mut self, session: &str, log: Option<&Path>, root: PathBuf) {
        let Some((_, list)) = self.lists.get_mut(session) else {
            return;
        };
        if list.insert(root.clone())
            && let Some(log) = log
        {
            // Best effort: without the line the edit events still say it.
            let _ = events::append_line(log, &listed_line(session, &root));
        }
    }

    /// At `let root = repo_info(dir).ok().flatten().map(|i| …`: A git error (unreadable or
    /// untrusted repository) leaves the folder out.
    fn root_of(&mut self, dir: &Path) -> Option<PathBuf> {
        if let Some((at, root)) = self.folders.get(dir) {
            let keep = if root.is_some() {
                FOUND_FOR
            } else {
                MISSING_FOR
            };
            if at.elapsed() < keep {
                return root.clone();
            }
        }
        let root = repo_info(dir).ok().flatten().map(|i| i.toplevel);
        self.folders
            .insert(dir.to_path_buf(), (Instant::now(), root.clone()));
        root
    }

    /// The worktrees of the Sessions `sessions`, sorted by path, each with whether another
    /// terminal's Session lists it too. Removed ones are left out.
    pub fn of(&self, sessions: &[String]) -> Vec<(PathBuf, bool)> {
        let listed: BTreeSet<&PathBuf> = sessions
            .iter()
            .filter_map(|s| self.lists.get(s))
            .flat_map(|(_, roots)| roots)
            .filter(|root| root.join(".git").exists())
            .collect();
        listed
            .into_iter()
            .map(|root| (root.clone(), self.users(root).len() > 1))
            .collect()
    }

    /// The terminals whose Sessions list `root`, closed ones included.
    pub fn users(&self, root: &Path) -> Vec<TerminalId> {
        let users: BTreeSet<TerminalId> = self
            .lists
            .values()
            .filter(|(_, roots)| roots.contains(root))
            .map(|(id, _)| *id)
            .collect();
        users.into_iter().collect()
    }
}

/// The log line that lists `root` for the Session.
fn listed_line(session: &str, root: &Path) -> String {
    let event = KilnEvent::WorktreeListed {
        root: root.to_string_lossy().into_owned(),
    };
    kiln_line(session, OffsetDateTime::now_utc(), &event)
}

/// The worktrees listed by the earlier Sessions that ran the agent conversation `conversation`,
/// for the Session that resumes it in the log `own`. Reads the logs newest first, back to the
/// one that did not itself resume the conversation. A turn left open in one of them is compared
/// up to its last event.
fn listed_before(own: &Path, conversation: &str) -> Vec<PathBuf> {
    let Some(Ok(dir)) = own.parent().map(std::fs::read_dir) else {
        return Vec::new();
    };
    let mut logs: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter(|p| p.file_name() != own.file_name())
        .collect();
    logs.sort_unstable_by(|a, b| b.cmp(a));
    let mut found = Worktrees::default();
    let mut ids = Vec::new();
    for log in logs {
        let Ok(bytes) = std::fs::read(&log) else {
            continue;
        };
        if !String::from_utf8_lossy(&bytes).contains(conversation) {
            continue;
        }
        let Ok(tail) = events::read_from(&log, 0) else {
            continue;
        };
        let (mut ran, mut resumed) = (false, false);
        for rec in &tail.records {
            match &rec.entry {
                Entry::Kiln(KilnEvent::SessionStarted { resumed_from, .. }) => {
                    resumed = resumed_from.as_deref() == Some(conversation);
                }
                Entry::Hook(h) if !h.subagent => {
                    ran |= h.raw.get("session_id").and_then(Value::as_str) == Some(conversation);
                }
                _ => {}
            }
        }
        if !ran && !resumed {
            continue;
        }
        let id = log.file_stem().unwrap_or_default().to_string_lossy();
        found.take(&id, TerminalId(0), &log, false, &tail.records);
        if let Some(turn) = found.turns.remove(id.as_ref()) {
            found.compare(&id, &log, false, &[turn.cut_off()]);
        }
        ids.push(id.into_owned());
        if !resumed {
            break;
        }
    }
    let roots: BTreeSet<PathBuf> = ids
        .iter()
        .filter_map(|id| found.lists.get(id))
        .flat_map(|(_, roots)| roots.iter().cloned())
        .collect();
    roots.into_iter().collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::dirs::Dirs;
    use serde_json::json;
    use std::time::SystemTime;

    /// An event log in a temporary folder, as the hook and Kiln write it.
    struct Log {
        dirs: Dirs,
        tmp: tempfile::TempDir,
    }

    impl Log {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
            Self { dirs, tmp }
        }

        fn repo(&self, name: &str) -> PathBuf {
            let dir = self.tmp.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            crate::git::git(&dir, ["init", "-q"], &[], crate::git::SHORT).unwrap();
            clean_path(&dir.to_string_lossy())
        }

        fn path(&self, session: &str) -> PathBuf {
            self.dirs.events_dir().join(format!("{session}.jsonl"))
        }

        fn hook(&self, session: &str, conversation: &str, event: &str, tool: &str, file: &Path) {
            let line = json!({"v": 1, "ts": "2026-01-01T00:00:00Z", "session": session,
                "payload": {"hook_event_name": event, "session_id": conversation,
                    "tool_name": tool, "cwd": self.tmp.path(),
                    "tool_input": {"file_path": file, "command": "cargo test"}}});
            events::append_line(&self.path(session), &format!("{line}\n")).unwrap();
        }

        fn edit(&self, session: &str, conversation: &str, repo: &Path) {
            self.hook(
                session,
                conversation,
                "PostToolUse",
                "Edit",
                &repo.join("f"),
            );
        }

        fn read(&self, lists: &mut Worktrees, session: &str, terminal: u64) {
            let log = self.path(session);
            let records = events::read_from(&log, 0).unwrap().records;
            lists.read(session, TerminalId(terminal), &log, &records);
        }
    }

    fn roots(lists: &Worktrees, session: &str) -> Vec<PathBuf> {
        let of = lists.of(&[session.to_owned()]);
        of.into_iter().map(|(root, _)| root).collect()
    }

    #[test]
    fn a_session_lists_only_the_worktrees_its_own_edit_tools_wrote_in() {
        let log = Log::new();
        let (a, b) = (log.repo("a"), log.repo("b"));
        log.edit("s1", "c1", &a);
        log.edit("s2", "c2", &b);
        // Session 2 only reads and runs commands in A, and an edit there fails.
        log.hook("s2", "c2", "PostToolUse", "Read", &a.join("f"));
        log.hook("s2", "c2", "PostToolUse", "Bash", &a.join("f"));
        log.hook("s2", "c2", "PostToolUseFailure", "Edit", &a.join("f"));
        log.hook("s3", "c3", "PostToolUse", "Bash", &a.join("f"));
        let mut lists = Worktrees::default();
        for (terminal, session) in (1..).zip(["s1", "s2", "s3"]) {
            log.read(&mut lists, session, terminal);
        }
        assert_eq!(roots(&lists, "s1"), std::slice::from_ref(&a));
        assert_eq!(roots(&lists, "s2"), std::slice::from_ref(&b));
        assert!(roots(&lists, "s3").is_empty());
    }

    #[test]
    fn a_worktree_is_listed_once_logged_and_shared() {
        let log = Log::new();
        let a = log.repo("a");
        log.edit("s1", "c1", &a);
        log.edit("s1", "c1", &a);
        log.edit("s2", "c2", &a);
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s1", 1);
        log.read(&mut lists, "s1", 1);
        log.read(&mut Worktrees::default(), "s1", 1);
        let text = std::fs::read_to_string(log.path("s1")).unwrap();
        assert_eq!(text.matches("worktree_listed").count(), 1, "{text}");
        log.read(&mut lists, "s2", 2);
        assert_eq!(lists.of(&["s1".to_owned()]), vec![(a.clone(), true)]);
        assert_eq!(lists.users(&a), [TerminalId(1), TerminalId(2)]);
    }

    #[test]
    fn a_removed_worktree_leaves_the_list_and_is_not_credited_to_the_folder_above() {
        let log = Log::new();
        let main = log.repo("main");
        let nested = log.repo("main/nested");
        log.edit("s1", "c1", &nested);
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s1", 1);
        assert_eq!(roots(&lists, "s1"), std::slice::from_ref(&nested));
        std::fs::remove_dir_all(&nested).unwrap();
        assert!(roots(&lists, "s1").is_empty());
        // A new read of the log, as after a restart, does not name the main checkout.
        let mut again = Worktrees::default();
        log.read(&mut again, "s1", 1);
        assert!(roots(&again, "s1").is_empty());
        assert!(main.is_dir());
    }

    #[test]
    fn a_resumed_session_keeps_the_list_of_the_logs_before_it() {
        let log = Log::new();
        let (a, b, c) = (log.repo("a"), log.repo("b"), log.repo("c"));
        let resumed = |session: &str, conversation: &str| {
            let line = json!({"v": 1, "ts": "2026-01-01T00:00:00Z", "session": session,
                "kiln": {"type": "session_started", "binding": {"kind": "scratch"},
                    "workspace": "w", "cwd": "c", "agent": "claude",
                    "resumed_from": conversation}});
            events::append_line(&log.path(session), &format!("{line}\n")).unwrap();
        };
        log.edit("1", "conv-1", &a);
        resumed("2", "conv-1");
        log.edit("2", "conv-1", &b);
        resumed("3", "conv-1");
        log.edit("4", "other", &c);
        let mut both = vec![a.clone(), b];
        both.sort();
        let own = log.path("9");
        assert_eq!(listed_before(&own, "conv-1"), both);
        assert!(listed_before(&own, "conv-9").is_empty());
        // The resumed Session takes the list over, and says so in its own log.
        resumed("9", "conv-1");
        let mut lists = Worktrees::default();
        log.read(&mut lists, "9", 9);
        assert_eq!(roots(&lists, "9"), both);
        let mut again = Worktrees::default();
        log.read(&mut again, "9", 9);
        assert_eq!(roots(&again, "9"), both);
    }

    #[test]
    fn a_path_with_another_spelling_is_the_same_worktree() {
        let log = Log::new();
        let a = log.repo("Repo");
        std::fs::create_dir(a.join("sub")).unwrap();
        log.edit("s1", "c1", &a);
        #[cfg(windows)]
        let other = PathBuf::from(a.to_string_lossy().to_uppercase().replace('\\', "/"));
        #[cfg(unix)]
        let other = {
            let link = log.tmp.path().join("link");
            std::os::unix::fs::symlink(&a, &link).unwrap();
            link
        };
        log.edit("s1", "c1", &other.join("sub"));
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s1", 1);
        assert_eq!(roots(&lists, "s1"), [a]);
    }

    /// A turn of commands, its window well after the repositories of the test were set up.
    struct TurnAt(OffsetDateTime);

    impl TurnAt {
        fn new() -> Self {
            let soon = OffsetDateTime::now_utc().unix_timestamp() + 1000;
            Self(OffsetDateTime::from_unix_timestamp(soon).unwrap())
        }

        fn line(&self, log: &Log, session: &str, after: u64, payload: Value) {
            let ts = self.0 + Duration::from_secs(after);
            let ts = ts.format(&time::format_description::well_known::Rfc3339);
            let line = json!({"v": 1, "ts": ts.unwrap(), "session": session, "payload": payload});
            events::append_line(&log.path(session), &format!("{line}\n")).unwrap();
        }

        fn command(&self, log: &Log, session: &str, cwd: &Path, command: &str) {
            let payload = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                "cwd": cwd, "tool_input": {"command": command}});
            self.line(log, session, 0, payload);
        }

        fn event(&self, log: &Log, session: &str, after: u64, name: &str) {
            self.line(log, session, after, json!({"hook_event_name": name}));
        }

        /// Writes `file` as of `after` seconds into the turn (before it, when negative).
        fn write(&self, file: &Path, after: i64) {
            std::fs::write(file, "x").unwrap();
            let at = SystemTime::from(self.0) + Duration::from_secs(1000)
                - Duration::from_secs(u64::try_from(1000 - after).unwrap());
            let file = std::fs::File::options().write(true).open(file).unwrap();
            file.set_modified(at).unwrap();
        }
    }

    /// As Claude writes a path in a shell command.
    fn slashed(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    fn commit(repo: &Path, at: OffsetDateTime) {
        let date = format!("@{} +0000", at.unix_timestamp());
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(["commit", "-q", "--allow-empty", "-m", "m"])
            .env("GIT_COMMITTER_DATE", date)
            .current_dir(repo)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }

    #[test]
    fn a_command_that_changes_a_worktree_lists_it_when_the_turn_ends() {
        let log = Log::new();
        let (a, b, c) = (log.repo("a"), log.repo("b"), log.repo("c"));
        let (d, e) = (log.repo("d"), log.repo("e"));
        let turn = TurnAt::new();
        // `a` gets a new file, `b` only has one from before, `c` a commit that leaves it
        // clean, `d` nothing, and `e` changes but no command ran in it.
        turn.write(&b.join("old"), -600);
        turn.command(&log, "s1", &a, "make");
        turn.command(&log, "s1", &b, "make");
        turn.command(
            &log,
            "s1",
            &a,
            &format!("cd '{}' && git commit", slashed(&c)),
        );
        turn.command(&log, "s1", &d, "ls");
        turn.write(&a.join("new"), 1);
        commit(&c, turn.0 + Duration::from_secs(1));
        turn.write(&e.join("new"), 1);
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s1", 1);
        assert!(roots(&lists, "s1").is_empty(), "the turn has not ended");
        // The whole command was over before the first look.
        turn.event(&log, "s1", 2, "Stop");
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s1", 1);
        assert_eq!(roots(&lists, "s1"), [a, c]);
        let text = std::fs::read_to_string(log.path("s1")).unwrap();
        assert_eq!(text.matches("worktree_listed").count(), 2, "{text}");
    }

    #[test]
    fn a_change_before_the_first_command_in_a_worktree_does_not_list_it() {
        let log = Log::new();
        let (a, b) = (log.repo("a"), log.repo("b"));
        let turn = TurnAt::new();
        let later = TurnAt(turn.0 + Duration::from_secs(100));
        turn.command(&log, "s1", &b, "make");
        // Both written between the two commands: `a` by the user, `b` by its command.
        turn.write(&a.join("user"), 50);
        turn.write(&b.join("new"), 50);
        later.command(&log, "s1", &a, "ls");
        // A later command in `b` does not move the start of its window.
        later.command(&log, "s1", &b, "ls");
        turn.event(&log, "s1", 200, "Stop");
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s1", 1);
        assert_eq!(roots(&lists, "s1"), [b]);
    }

    #[test]
    fn a_deleted_file_counts_and_another_sessions_edit_does_not() {
        let log = Log::new();
        let (a, b) = (log.repo("a"), log.repo("b"));
        let turn = TurnAt::new();
        turn.write(&a.join("gone"), -600);
        crate::git::git(&a, ["add", "gone"], &[], crate::git::SHORT).unwrap();
        std::fs::remove_file(a.join("gone")).unwrap();
        // Session 2 wrote the only new file in `b`, where Session 1 ran its tests.
        turn.write(&b.join("theirs"), 1);
        let payload = json!({"hook_event_name": "PostToolUse", "tool_name": "Write",
            "cwd": b, "tool_input": {"file_path": b.join("theirs")}});
        turn.line(&log, "s2", 1, payload);
        // Written when its line says, like a real log.
        let theirs = std::fs::File::options().append(true).open(log.path("s2"));
        let at = SystemTime::from(turn.0) + Duration::from_secs(1);
        theirs.unwrap().set_modified(at).unwrap();
        // A folder's time cannot be set everywhere, so the turn of `a` is around now.
        let now = TurnAt(OffsetDateTime::now_utc() - Duration::from_secs(5));
        now.command(&log, "s3", &a, "rm gone");
        now.event(&log, "s3", 60, "Stop");
        turn.command(&log, "s1", &b, "cargo test");
        turn.event(&log, "s1", 2, "Stop");
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s1", 1);
        log.read(&mut lists, "s2", 2);
        log.read(&mut lists, "s3", 3);
        assert!(roots(&lists, "s1").is_empty());
        assert_eq!(roots(&lists, "s2"), std::slice::from_ref(&b));
        assert_eq!(roots(&lists, "s3"), std::slice::from_ref(&a));
    }

    #[test]
    fn an_old_deletion_beside_another_sessions_new_file_does_not_count() {
        let log = Log::new();
        let a = log.repo("a");
        let src = a.join("src");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("old"), "x").unwrap();
        crate::git::git(&a, ["add", "src/old"], &[], crate::git::SHORT).unwrap();
        std::fs::remove_file(src.join("old")).unwrap();
        // A folder's time cannot be set everywhere, so the turn is around now.
        let now = TurnAt(OffsetDateTime::now_utc() - Duration::from_secs(5));
        now.command(&log, "s2", &a, "cargo test");
        // Session 1 creates a file beside the deleted one, which dates the folder.
        std::fs::write(src.join("new"), "x").unwrap();
        let payload = json!({"hook_event_name": "PostToolUse", "tool_name": "Write",
            "cwd": a, "tool_input": {"file_path": src.join("new")}});
        now.line(&log, "s1", 5, payload);
        now.event(&log, "s2", 60, "Stop");
        let mut lists = Worktrees::default();
        log.read(&mut lists, "s2", 2);
        assert!(roots(&lists, "s2").is_empty());
    }

    #[test]
    fn a_cut_off_turn_is_compared_up_to_its_last_event() {
        let log = Log::new();
        let (a, b) = (log.repo("a"), log.repo("b"));
        let turn = TurnAt::new();
        turn.command(&log, "1", &a, "make");
        turn.event(&log, "1", 5, "Notification");
        turn.write(&a.join("new"), 3);
        turn.command(&log, "2", &b, "make");
        turn.write(&b.join("late"), 600);
        // A new prompt ends the turn that had no Stop.
        turn.event(&log, "2", 700, "UserPromptSubmit");
        let mut lists = Worktrees::default();
        log.read(&mut lists, "2", 2);
        assert!(
            roots(&lists, "2").is_empty(),
            "written after the last event"
        );
        // As after a restart: the resumed Session compares the log left open.
        let line = json!({"v": 1, "ts": "2026-01-01T00:00:00Z", "session": "1",
            "kiln": {"type": "session_started", "binding": {"kind": "scratch"},
                "workspace": "w", "cwd": "c", "agent": "claude", "resumed_from": "conv"}});
        events::append_line(&log.path("1"), &format!("{line}\n")).unwrap();
        assert_eq!(
            listed_before(&log.path("9"), "conv"),
            std::slice::from_ref(&a)
        );
        // Opening the diff looks at a turn still running.
        let now = TurnAt(OffsetDateTime::now_utc() - Duration::from_secs(5));
        now.command(&log, "3", &b, "make");
        now.write(&b.join("new"), 2);
        let mut lists = Worktrees::default();
        log.read(&mut lists, "3", 3);
        assert!(roots(&lists, "3").is_empty());
        lists.compare_open("3", &log.path("3"));
        assert_eq!(roots(&lists, "3"), [b]);
    }
}
