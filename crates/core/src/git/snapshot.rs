//! Snapshots (ADR-0005): the working tree as a commit, built from a temporary index so the
//! user's index, working tree, stash list and `HEAD` are never touched.
//!
//! The temporary index starts as a copy of the real one (so unchanged files are recognised by
//! their stat data and not re-read), then `git add -A` brings it to the working tree
//! (respecting `.gitignore`), `write-tree` stores the tree and `commit-tree` wraps it in a commit
//! with a fixed identity, so no git user configuration is needed. Refs under `refs/kiln/` keep
//! the objects alive.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{LONG, SHORT, git, git_in_dir, head_commit, repo_info, text};
use crate::error::Result;
use crate::events::{KilnEvent, SnapKind, append_line, kiln_line};

/// Commit identity of snapshots.
const IDENTITY_NAME: &str = "Kiln";
const IDENTITY_EMAIL: &str = "kiln@localhost";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Root of the working tree.
    pub repo: PathBuf,
    /// The shared git dir (objects and refs).
    pub common: PathBuf,
    /// `HEAD` when the snapshot was taken; `None` in a repository without commits.
    pub head: Option<String>,
    pub tree: String,
    pub commit: String,
}

/// Ref that keeps a Session's snapshot alive.
pub fn ref_name(session: &str, kind: SnapKind) -> String {
    format!("refs/kiln/sessions/{session}/{}", kind.as_str())
}

/// Deletes the temporary index (and a leftover lock) when dropped.
struct TempIndex(PathBuf);

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let mut lock = self.0.as_os_str().to_owned();
        lock.push(".lock");
        let _ = fs::remove_file(PathBuf::from(lock));
    }
}

/// Copies the real index to `tmp` so the snapshot reuses its stat data, and gives the copy the
/// real index's modification time. Git treats an entry as racily clean (and compares content) when
/// its mtime is not older than the index file's; a copy with a fresh mtime would make such entries
/// look trustworthy and a same-size edit made in the same timestamp tick would be missed. The
/// time is read before the copy, so a concurrent index write can only make the copy look older.
/// False (nothing left at `tmp`) when there is no index or the time cannot be copied; the caller
/// then starts from `HEAD`, which is slower but always correct.
pub fn seed_index(real: &Path, tmp: &Path) -> bool {
    if !real.is_file() {
        return false;
    }
    let Ok(mtime) = fs::metadata(real).and_then(|m| m.modified()) else {
        return false;
    };
    let ok = fs::copy(real, tmp).is_ok()
        && fs::OpenOptions::new()
            .write(true)
            .open(tmp)
            .and_then(|f| f.set_modified(mtime))
            .is_ok();
    if !ok {
        let _ = fs::remove_file(tmp);
    }
    ok
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Snapshots the working tree containing `cwd`, untracked files included, ignored files
/// excluded. `None` when `cwd` is not in a git working tree. `label` becomes the commit message.
///
/// At `let tmp = TempIndex(info.git_dir.join(format!`: Next to the real index, so a split index
/// finds its shared part.
pub fn take(cwd: &Path, label: &str) -> Result<Option<Snapshot>> {
    let Some(info) = repo_info(cwd)? else {
        return Ok(None);
    };
    let head = head_commit(&info.toplevel);
    let tmp = TempIndex(info.git_dir.join(format!(
        "kiln-snapshot-{}-{}.index",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )));
    let real = info.git_dir.join("index");
    let seeded = seed_index(&real, &tmp.0);
    let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", tmp.0.as_os_str())];
    if !seeded && let Some(h) = &head {
        git(&info.toplevel, ["read-tree", h.as_str()], &env, LONG)?;
    }
    git(&info.toplevel, ["add", "-A"], &env, LONG)?;
    let tree = text(&git(&info.toplevel, ["write-tree"], &env, LONG)?);
    drop(tmp);
    let mut args: Vec<&str> = vec!["commit-tree", &tree, "-m", label];
    if let Some(h) = &head {
        args.extend(["-p", h]);
    }
    let identity: [(&str, &OsStr); 4] = [
        ("GIT_AUTHOR_NAME", OsStr::new(IDENTITY_NAME)),
        ("GIT_AUTHOR_EMAIL", OsStr::new(IDENTITY_EMAIL)),
        ("GIT_COMMITTER_NAME", OsStr::new(IDENTITY_NAME)),
        ("GIT_COMMITTER_EMAIL", OsStr::new(IDENTITY_EMAIL)),
    ];
    let commit = text(&git(&info.toplevel, args, &identity, SHORT)?);
    Ok(Some(Snapshot {
        repo: info.toplevel,
        common: info.common_dir,
        head,
        tree,
        commit,
    }))
}

/// Points `refs/kiln/sessions/<session>/<kind>` at `commit`. Fails when the ref exists already,
/// so two processes ending the same Session cannot both claim it.
pub fn write_ref(common: &Path, session: &str, kind: SnapKind, commit: &str) -> Result<()> {
    git_in_dir(
        common,
        ["update-ref", ref_name(session, kind).as_str(), commit, ""],
        SHORT,
    )
    .map(drop)
}

/// The commit and tree an existing snapshot ref points at.
fn existing(common: &Path, session: &str, kind: SnapKind) -> Option<(String, String)> {
    let name = ref_name(session, kind);
    let tree = format!("{name}^{{tree}}");
    let out = git_in_dir(
        common,
        [
            "rev-parse",
            "--verify",
            "--quiet",
            name.as_str(),
            tree.as_str(),
        ],
        SHORT,
    )
    .ok()?;
    let text = text(&out);
    let mut lines = text.lines();
    Some((lines.next()?.to_owned(), lines.next()?.to_owned()))
}

/// Removes a snapshot ref; a missing ref is fine.
pub fn delete_ref(common: &Path, session: &str, kind: SnapKind) -> Result<()> {
    git_in_dir(
        common,
        ["update-ref", "-d", ref_name(session, kind).as_str()],
        SHORT,
    )
    .map(drop)
}

/// Every `refs/kiln/sessions/...` ref of a repository (tests and diagnostics).
pub fn list_refs(common: &Path) -> Result<Vec<String>> {
    let out = git_in_dir(
        common,
        ["for-each-ref", "--format=%(refname)", "refs/kiln/sessions/"],
        SHORT,
    )?;
    Ok(text(&out).lines().map(str::to_owned).collect())
}

/// What recording a snapshot in a Session's log did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    Taken(Snapshot),
    /// The directory is not in a git working tree: nothing was logged.
    NotARepo,
    /// Git failed; a `snapshot_failed` line was logged.
    Failed(String),
}

/// Takes a snapshot for `session`, keeps it alive with a ref and appends the `snapshot_taken`
/// (or `snapshot_failed`) line to the Session's `log`. Never an error: a Session without a
/// snapshot only has no diff.
///
/// At `Err(e) => match existing(&s.common, session, kind)`: Another process took this snapshot
/// first: log that one, so the line exists even if the other process never got to write it.
pub fn record(log: &Path, session: &str, kind: SnapKind, cwd: &Path) -> Recorded {
    let label = format!("kiln snapshot {session} {}", kind.as_str());
    let result = take(cwd, &label).and_then(|snap| match snap {
        Some(s) => match write_ref(&s.common, session, kind, &s.commit) {
            Ok(()) => Ok(Some(s)),
            Err(e) => match existing(&s.common, session, kind) {
                Some((commit, tree)) => Ok(Some(Snapshot { commit, tree, ..s })),
                None => Err(e),
            },
        },
        None => Ok(None),
    });
    let now = time::OffsetDateTime::now_utc();
    match result {
        Ok(Some(s)) => {
            let event = KilnEvent::SnapshotTaken {
                kind,
                repo: s.repo.to_string_lossy().into_owned(),
                common: s.common.to_string_lossy().into_owned(),
                head: s.head.clone(),
                tree: s.tree.clone(),
                commit: s.commit.clone(),
            };
            let _ = append_line(log, &kiln_line(session, now, &event));
            Recorded::Taken(s)
        }
        Ok(None) => Recorded::NotARepo,
        Err(e) => {
            let error = e.to_string();
            let event = KilnEvent::SnapshotFailed {
                kind,
                error: error.clone(),
            };
            let _ = append_line(log, &kiln_line(session, now, &event));
            Recorded::Failed(error)
        }
    }
}
