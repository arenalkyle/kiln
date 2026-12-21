//! Session and whole-Ticket diffs from the recorded snapshots.

use std::collections::BTreeMap;
use std::path::Path;

use super::diff::{self, FileChange};
use super::repo_info;
use super::snapshot;
use crate::error::Result;
use crate::events::SnapKind;
use crate::index::{Index, SnapshotRow};
use crate::session::{SessionRecord, SessionState};

/// The changes of one repository between two snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoDiff {
    /// Root of the working tree.
    pub repo: String,
    /// Shared git dir, where the objects live.
    pub common: String,
    /// Earliest start snapshot commit.
    pub from: String,
    /// Latest end snapshot commit, or a live snapshot for a Session still running.
    pub to: String,
    /// True when `to` is a live snapshot taken just now (not kept by any ref).
    pub live: bool,
    /// The Sessions that contributed, oldest first.
    pub sessions: Vec<String>,
    pub files: Vec<FileChange>,
}

impl RepoDiff {
    pub fn added(&self) -> u64 {
        diff::totals(&self.files).0
    }

    pub fn removed(&self) -> u64 {
        diff::totals(&self.files).1
    }

    /// The unified patch of `path` (new or old path).
    pub fn patch(&self, path: &str) -> Result<Option<String>> {
        self.patch_with_context(path, None)
    }

    /// Like [`RepoDiff::patch`] with `context` lines around each change.
    pub fn patch_with_context(&self, path: &str, context: Option<u32>) -> Result<Option<String>> {
        match diff::find(&self.files, path) {
            Some(change) => diff::patch_with_context(
                Path::new(&self.common),
                &self.from,
                &self.to,
                change,
                context,
            )
            .map(Some),
            None => Ok(None),
        }
    }

    /// The sizes of `path` before and after, for the note on a binary file.
    pub fn sizes(&self, path: &str) -> (Option<u64>, Option<u64>) {
        let Some(change) = diff::find(&self.files, path) else {
            return (None, None);
        };
        let common = Path::new(&self.common);
        let old = change.old_path.as_deref().unwrap_or(&change.path);
        (
            diff::blob_size(common, &self.from, old),
            diff::blob_size(common, &self.to, &change.path),
        )
    }
}

/// What a Session's diff turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionDiff {
    /// The Session ran outside git.
    NotARepo,
    /// No usable start snapshot (git failed, or the Session predates snapshots).
    NoSnapshot(String),
    Diff(RepoDiff),
}

fn pick(rows: &[SnapshotRow], kind: SnapKind) -> Option<&SnapshotRow> {
    rows.iter().find(|r| r.kind == kind)
}

/// Why a Session has no start snapshot.
fn missing_start(session: &SessionRecord, rows: &[SnapshotRow]) -> SessionDiff {
    if let Some(r) = pick(rows, SnapKind::Start)
        && let Some(e) = &r.error
    {
        return SessionDiff::NoSnapshot(format!("the start snapshot failed: {e}"));
    }
    match repo_info(Path::new(&session.cwd)) {
        Ok(None) => SessionDiff::NotARepo,
        Ok(Some(_)) => SessionDiff::NoSnapshot(
            "no snapshot was recorded (the Session predates snapshots, or its folder was not a \
             git repository when it started)"
                .into(),
        ),
        Err(e) => SessionDiff::NoSnapshot(e.to_string()),
    }
}

/// A live snapshot of `cwd`, as `(commit, common)`; not kept by any ref.
fn live(cwd: &str) -> Result<Option<snapshot::Snapshot>> {
    snapshot::take(Path::new(cwd), "kiln live snapshot")
}

/// The diff of one Session: start snapshot to end snapshot, or to a fresh live snapshot while
/// the Session is still running (or ended without an end snapshot). Empty diffs are normal.
pub fn session_diff(index: &Index, session: &SessionRecord) -> Result<SessionDiff> {
    let rows = index.snapshots(&session.id)?;
    let Some(start) = pick(&rows, SnapKind::Start).filter(|r| r.is_ok()) else {
        return Ok(missing_start(session, &rows));
    };
    let (to, is_live) = match pick(&rows, SnapKind::End).filter(|r| r.is_ok()) {
        Some(end) => (end.commit.clone(), false),
        None => match live(&session.cwd) {
            Ok(Some(s)) => (s.commit, true),
            Ok(None) => {
                return Ok(SessionDiff::NoSnapshot(format!(
                    "{} is no longer in a git repository",
                    session.cwd
                )));
            }
            Err(e) => return Ok(SessionDiff::NoSnapshot(e.to_string())),
        },
    };
    let files = diff::summary(Path::new(&start.common), &start.commit, &to)?;
    Ok(SessionDiff::Diff(RepoDiff {
        repo: start.repo.clone(),
        common: start.common.clone(),
        from: start.commit.clone(),
        to,
        live: is_live,
        sessions: vec![session.id.clone()],
        files,
    }))
}

/// The whole-Ticket diffs, one per repository the Ticket's Sessions worked in: from the
/// earliest start snapshot to the latest end snapshot (a live snapshot when a Session in that
/// repository is still running).
pub fn ticket_diff(index: &Index, ticket: &str) -> Result<Vec<RepoDiff>> {
    let sessions: Vec<SessionRecord> = index
        .sessions()?
        .into_iter()
        .filter(|s| {
            s.binding
                .id()
                .is_some_and(|id| id.eq_ignore_ascii_case(ticket))
        })
        .collect();
    struct Group {
        common: String,
        starts: Vec<SnapshotRow>,
        ends: Vec<SnapshotRow>,
        running: Option<String>,
        sessions: Vec<String>,
    }
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for s in &sessions {
        let rows = index.snapshots(&s.id)?;
        let Some(start) = pick(&rows, SnapKind::Start).filter(|r| r.is_ok()) else {
            continue;
        };
        let g = groups.entry(start.repo.clone()).or_insert_with(|| Group {
            common: start.common.clone(),
            starts: Vec::new(),
            ends: Vec::new(),
            running: None,
            sessions: Vec::new(),
        });
        g.starts.push(start.clone());
        g.sessions.push(s.id.clone());
        match pick(&rows, SnapKind::End).filter(|r| r.is_ok()) {
            Some(end) => g.ends.push(end.clone()),
            None if s.state != SessionState::Ended => g.running = Some(s.cwd.clone()),
            None => {}
        }
    }
    let mut out = Vec::new();
    for (repo, mut g) in groups {
        g.starts.sort_by_key(|r| r.at);
        g.ends.sort_by_key(|r| r.at);
        g.sessions.sort();
        let Some(first) = g.starts.first() else {
            continue;
        };
        let (to, is_live) = match (&g.running, g.ends.last()) {
            (Some(cwd), _) => match live(cwd) {
                Ok(Some(s)) => (s.commit, true),
                _ => match g.ends.last() {
                    Some(e) => (e.commit.clone(), false),
                    None => continue,
                },
            },
            (None, Some(e)) => (e.commit.clone(), false),
            (None, None) => continue,
        };
        let files = diff::summary(Path::new(&g.common), &first.commit, &to)?;
        out.push(RepoDiff {
            repo,
            common: g.common.clone(),
            from: first.commit.clone(),
            to,
            live: is_live,
            sessions: g.sessions,
            files,
        });
    }
    Ok(out)
}
