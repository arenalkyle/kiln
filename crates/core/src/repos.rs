//! The diff sidebar's data (17.1): which repositories each Session (terminal) works in, and each
//! repository's uncommitted files. Folders outside a git working tree never appear. Everything
//! here runs git or reads processes; call it off the UI thread.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::folders::ProcessTable;
use crate::git::diff::{self, FileChange};
use crate::git::{LONG, git, head_commit, repo_info};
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

/// Remembers, until Kiln quits, which repositories each Session worked in.
#[derive(Debug, Default)]
pub struct RepoTracker {
    repos: BTreeMap<TerminalId, BTreeSet<PathBuf>>,
    closed: BTreeSet<TerminalId>,
}

impl RepoTracker {
    /// Records that `session` worked in `folders`; those outside git are ignored.
    pub fn observe<P: AsRef<Path>>(&mut self, session: TerminalId, folders: &[P]) {
        for dir in folders {
            // A git error (unreadable or untrusted repository) leaves the folder out.
            if let Ok(Some(info)) = repo_info(dir.as_ref()) {
                self.repos.entry(session).or_default().insert(info.toplevel);
            }
        }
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
        let open: Vec<_> = terminals
            .ids()
            .into_iter()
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
    let mut files = Vec::new();
    let mut untracked: Vec<String> = Vec::new();
    if head_commit(root).is_some() {
        let run = |mode: &str| {
            let args = ["diff", mode, "-M", "-z", "--no-ext-diff", "--no-textconv"];
            git(root, args.into_iter().chain(["HEAD", "--"]), &[], LONG)
        };
        let status = diff::parse_status(&run("--name-status")?)?;
        let counts: BTreeMap<_, _> = diff::parse_numstat(&run("--numstat")?)
            .into_iter()
            .collect();
        files.extend(status.into_iter().map(|(status, old_path, path)| {
            let (added, removed) = counts.get(&path).copied().unwrap_or((Some(0), Some(0)));
            ChangedFile {
                change: FileChange {
                    path,
                    old_path,
                    status,
                    added,
                    removed,
                },
                untracked: false,
            }
        }));
        untracked = lines(root, &["ls-files", "-z", "--others", "--exclude-standard"])?;
    } else {
        // No commit yet: everything is new, staged or not.
        let all = lines(
            root,
            &[
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ],
        )?;
        let staged: BTreeSet<_> = lines(root, &["ls-files", "-z", "--cached"])?
            .into_iter()
            .collect();
        for path in all {
            if staged.contains(&path) {
                if root.join(&path).exists() {
                    files.push(added_file(root, path, false));
                }
            } else {
                untracked.push(path);
            }
        }
    }
    // A trailing `/` is a repository nested inside this one; it is its own group.
    let untracked = untracked.into_iter().filter(|p| !p.ends_with('/'));
    files.extend(untracked.map(|p| added_file(root, p, true)));
    files.sort_by(|a, b| a.change.path.cmp(&b.change.path));
    Ok(files)
}

fn added_file(root: &Path, path: String, untracked: bool) -> ChangedFile {
    let added = count_lines(&root.join(&path));
    ChangedFile {
        change: FileChange {
            path,
            old_path: None,
            status: 'A',
            added,
            removed: added.map(|_| 0),
        },
        untracked,
    }
}

/// Lines as git counts them; `None` for a binary, huge or unreadable file. Links are not
/// followed.
fn count_lines(path: &Path) -> Option<u64> {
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
    let newlines = bytes.iter().filter(|b| **b == b'\n').count() as u64;
    Some(newlines + u64::from(bytes.last().is_some_and(|b| *b != b'\n')))
}
