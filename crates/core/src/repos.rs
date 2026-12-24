//! The diff sidebar's data (17.1): which repositories each Session (terminal) works in, and each
//! repository's uncommitted files. Folders outside a git working tree never appear. Everything
//! here runs git or reads processes; call it off the UI thread.

mod gh;
mod range;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use gh::{PR_BASE_TTL, PrBases, pr_base};
pub use range::{
    Commit, Ends, MAX_COMMITS, Selection, base_ref, branch_commits, current_branch, default_branch,
    ends, files, patch, review_diff,
};

use crate::error::Result;
use crate::folders::ProcessTable;
use crate::git::diff::FileChange;
use crate::git::{LONG, git, repo_info};
use crate::terminal::{TerminalId, TerminalService};

/// Untracked files larger than this are not read for a line count.
const MAX_COUNTED: u64 = 2 * 1024 * 1024;

/// One uncommitted file. `change.path` is relative to the repository, with `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    /// `added`/`removed` are `None` for a binary or very large file.
    pub change: FileChange,
    /// Not yet known to git (`change.status` is then `A`).
    pub untracked: bool,
}

/// One repository (a linked worktree is its own) and its uncommitted files, sorted by path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoGroup {
    pub root: PathBuf,
    /// Another Session was active here, now or earlier in this run.
    pub shared: bool,
    pub files: Vec<ChangedFile>,
}

/// How long the repository of a folder is believed before git is asked again.
const FOUND_FOR: Duration = Duration::from_secs(60);
const MISSING_FOR: Duration = Duration::from_secs(10);

/// Remembers, until Kiln quits, which repositories each Session worked in.
#[derive(Debug, Default)]
pub struct RepoTracker {
    repos: BTreeMap<TerminalId, BTreeSet<PathBuf>>,
    closed: BTreeSet<TerminalId>,
    /// Folders already looked up, so the poll does not run git for each every time.
    folders: HashMap<PathBuf, (Instant, Option<PathBuf>)>,
}

impl RepoTracker {
    /// Records that `session` worked in `folders`; those outside git are ignored.
    pub fn observe<P: AsRef<Path>>(&mut self, session: TerminalId, folders: &[P]) {
        for dir in folders {
            if let Some(root) = self.root_of(dir.as_ref()) {
                self.repos.entry(session).or_default().insert(root);
            }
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

    /// The Sessions that worked in the repository at `root`, closed ones left out.
    pub fn users(&self, root: &Path) -> Vec<TerminalId> {
        self.repos
            .iter()
            .filter(|(id, roots)| !self.closed.contains(id) && roots.contains(root))
            .map(|(id, _)| *id)
            .collect()
    }

    /// The Session's terminal is gone: it is no longer listed, but still makes a repository
    /// shared.
    pub fn close(&mut self, session: TerminalId) {
        self.closed.insert(session);
    }

    /// Observes every running terminal of `terminals` and closes those no longer there. Claude
    /// Sessions also need [`hook_folders`](crate::folders::hook_folders) passed to
    /// [`observe`](Self::observe).
    pub fn refresh(&mut self, terminals: &TerminalService) {
        self.refresh_only(terminals, &terminals.ids());
    }

    /// [`refresh`](Self::refresh) for the terminals in `ids`, which leaves out ones that are not
    /// Sessions (a reviewer's).
    pub fn refresh_only(&mut self, terminals: &TerminalService, ids: &[TerminalId]) {
        let open: Vec<_> = ids
            .iter()
            .copied()
            .filter_map(|id| terminals.get(id))
            .collect();
        let gone: Vec<_> = self
            .repos
            .keys()
            .filter(|id| open.iter().all(|t| t.id() != **id))
            .copied()
            .collect();
        self.closed.extend(gone);
        let pids: Vec<u32> = open.iter().filter_map(|t| t.live_pid()).collect();
        let table = ProcessTable::read(&pids);
        for terminal in &open {
            let folders = terminal.folders_in(&table);
            self.observe(terminal.id(), &folders.all);
        }
    }

    /// The repositories of `session`, or of all open Sessions for `None`, each with whether it
    /// is shared. Sorted by path; ones that no longer exist are left out.
    pub fn repos(&self, session: Option<TerminalId>) -> Vec<(PathBuf, bool)> {
        let listed: BTreeSet<&PathBuf> = self
            .repos
            .iter()
            .filter(|(id, _)| match session {
                Some(s) => **id == s,
                None => !self.closed.contains(id),
            })
            .flat_map(|(_, roots)| roots)
            .filter(|root| root.is_dir())
            .collect();
        listed
            .into_iter()
            .map(|root| {
                let users = self.repos.values().filter(|r| r.contains(root)).count();
                (root.clone(), users > 1)
            })
            .collect()
    }

    /// [`repos`](Self::repos) with their uncommitted files. A repository git cannot read is
    /// left out.
    pub fn groups(&self, session: Option<TerminalId>) -> Vec<RepoGroup> {
        self.repos(session)
            .into_iter()
            .filter_map(|(root, shared)| {
                let files = uncommitted(&root).ok()?;
                Some(RepoGroup {
                    root,
                    shared,
                    files,
                })
            })
            .collect()
    }
}

fn lines(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = git(root, args, &[], LONG)?;
    Ok(out
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

/// The working tree of the repository at `root` against `HEAD`, staged and unstaged, untracked
/// (not ignored) files included. Sorted by path.
pub fn uncommitted(root: &Path) -> Result<Vec<ChangedFile>> {
    files(root, &ends(root, None, &Selection::Uncommitted)?)
}

/// An untracked file, with its line count when `count`.
fn added_file(root: &Path, path: String, count: bool) -> ChangedFile {
    let added = count
        .then(|| read_text_file(&root.join(&path)))
        .flatten()
        .map(|t| t.lines().count() as u64);
    ChangedFile {
        change: FileChange {
            path,
            old_path: None,
            status: 'A',
            added,
            removed: added.map(|_| 0),
        },
        untracked: true,
    }
}

/// The text of a file; `None` for a binary, huge or unreadable one. Links are not followed.
fn read_text_file(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_COUNTED {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_COUNTED)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
