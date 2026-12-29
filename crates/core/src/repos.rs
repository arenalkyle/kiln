//! The diff sidebar's data (17.1): which worktrees each Session's Claude edited in
//! ([`Worktrees`]), and each repository's uncommitted files. Everything here runs git; call it
//! off the UI thread.

mod gh;
mod range;
mod worktrees;

use std::io::Read;
use std::path::Path;

pub use gh::{PR_BASE_TTL, PrBases, pr_base};
pub use range::{
    Commit, Ends, MAX_COMMITS, Selection, base_ref, branch_commits, current_branch, default_branch,
    ends, files, patch, review_diff,
};
pub use worktrees::{Worktrees, edits_tracked};
pub(crate) use worktrees::{listed_before, listed_line};

use crate::error::Result;
use crate::git::diff::FileChange;
use crate::git::{LONG, git};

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
