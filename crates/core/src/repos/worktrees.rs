//! Which worktrees each Session's Claude edited in (ADR-0032), from the event log. A worktree is
//! listed once and said so in the Session's log, so the list survives a restart and a resume.
//! Runs git; call it off the UI thread.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::dirs::Dirs;
use crate::events::{self, Entry, HookEvent, HookKind, KilnEvent, Record, kiln_line};
use crate::git::{clean_path, repo_info};
use crate::session::{is_claude, split_command};
use crate::terminal::TerminalId;
use crate::time::OffsetDateTime;

/// How long the repository of a folder is believed before git is asked again.
const FOUND_FOR: Duration = Duration::from_secs(60);
const MISSING_FOR: Duration = Duration::from_secs(10);

/// Whether Kiln can know what the agent edits: Claude Code has Kiln's hooks, and any other
/// agent counts once a hook event of it has arrived.
pub fn edits_tracked(agent: &str, hook_events: u64) -> bool {
    hook_events > 0 || split_command(agent).first().is_some_and(|p| is_claude(p))
}

/// The file an edit tool wrote. Only a call that succeeded counts.
fn edited_file(event: &HookEvent) -> Option<PathBuf> {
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
}

impl Worktrees {
    /// Takes in new records of the Session's log. With `log`, a worktree listed for the first
    /// time is written there.
    ///
    /// At `.filter(|d| d.is_dir())`: An edit whose folder is gone is left out, not credited to a
    /// folder above it: that would turn a removed nested worktree into its main checkout.
    pub fn read(
        &mut self,
        session: &str,
        terminal: TerminalId,
        log: Option<&Path>,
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
                self.list(session, log, root);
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
pub(crate) fn listed_line(session: &str, root: &Path) -> String {
    let event = KilnEvent::WorktreeListed {
        root: root.to_string_lossy().into_owned(),
    };
    kiln_line(session, OffsetDateTime::now_utc(), &event)
}

/// The worktrees listed by the earlier Sessions that ran the agent conversation `conversation`,
/// for the Session that resumes it. Reads the logs newest first, back to the one that did not
/// itself resume the conversation.
pub(crate) fn listed_before(dirs: &Dirs, conversation: &str) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(dirs.events_dir()) else {
        return Vec::new();
    };
    let mut logs: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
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
        found.read(&id, TerminalId(0), None, &tail.records);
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
    use serde_json::json;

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
            lists.read(session, TerminalId(terminal), Some(&log), &records);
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
        assert_eq!(listed_before(&log.dirs, "conv-1"), both);
        assert!(listed_before(&log.dirs, "conv-9").is_empty());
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

    #[test]
    fn only_claude_is_tracked_without_a_hook_event() {
        assert!(edits_tracked("claude --model x", 0));
        assert!(edits_tracked("other-agent", 1));
        assert!(!edits_tracked("other-agent", 0));
    }
}
