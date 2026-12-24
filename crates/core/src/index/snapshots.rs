//! Git snapshots in the index (derived from `snapshot_taken` / `snapshot_failed` log lines),
//! the end snapshots of Sessions that just ended, and pruning of old snapshot refs.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Row, params};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::Index;
use crate::dirs::Dirs;
use crate::error::Result;
use crate::events::{KilnEvent, SnapKind};
use crate::git::snapshot::{self, Recorded};
use crate::session::{SessionState, workspace_key_of};

/// One snapshot (or failed attempt) of a Session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRow {
    pub session: String,
    pub kind: SnapKind,
    /// Root of the working tree (empty for a failure).
    pub repo: String,
    /// Shared git dir (empty for a failure).
    pub common: String,
    pub head: Option<String>,
    pub tree: String,
    /// The snapshot commit; empty when the attempt failed.
    pub commit: String,
    pub error: Option<String>,
    pub at: OffsetDateTime,
}

impl SnapshotRow {
    pub fn is_ok(&self) -> bool {
        !self.commit.is_empty()
    }
}

const COLS: &str = "session, kind, repo, common, head, tree, commit_id, error, ts";

fn from_row(r: &Row<'_>) -> rusqlite::Result<SnapshotRow> {
    let kind: String = r.get(1)?;
    let ts: String = r.get(8)?;
    Ok(SnapshotRow {
        session: r.get(0)?,
        kind: SnapKind::parse(&kind).unwrap_or(SnapKind::Start),
        repo: r.get(2)?,
        common: r.get(3)?,
        head: r.get(4)?,
        tree: r.get(5)?,
        commit: r.get(6)?,
        error: r.get(7)?,
        at: OffsetDateTime::parse(&ts, &Rfc3339).unwrap_or(OffsetDateTime::UNIX_EPOCH),
    })
}

/// Stores one snapshot event; the first line for a (Session, kind) wins, as it does on rebuild.
pub(super) fn save(
    tx: &rusqlite::Transaction<'_>,
    session: &str,
    at: OffsetDateTime,
    event: &KilnEvent,
) -> Result<()> {
    let ts = at.format(&Rfc3339).unwrap_or_default();
    match event {
        KilnEvent::SnapshotTaken {
            kind,
            repo,
            common,
            head,
            tree,
            commit,
        } => {
            tx.execute(
                "INSERT OR IGNORE INTO snapshots (session, kind, repo, common, head, tree, commit_id, error, ts)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
                params![session, kind.as_str(), repo, common, head, tree, commit, ts],
            )?;
        }
        KilnEvent::SnapshotFailed { kind, error } => {
            tx.execute(
                "INSERT OR IGNORE INTO snapshots (session, kind, repo, common, head, tree, commit_id, error, ts)
                 VALUES (?1, ?2, '', '', NULL, '', '', ?3, ?4)",
                params![session, kind.as_str(), error, ts],
            )?;
        }
        _ => {}
    }
    Ok(())
}

/// What a prune did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PruneReport {
    /// Sessions whose snapshots were dropped.
    pub sessions: usize,
    /// Snapshot refs removed from repositories.
    pub refs: usize,
}

impl Index {
    /// The snapshots (and failed attempts) of one Session.
    pub fn snapshots(&self, session: &str) -> Result<Vec<SnapshotRow>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {COLS} FROM snapshots WHERE session = ?1 ORDER BY kind DESC"
        ))?;
        let rows = stmt.query_map([session], from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every snapshot of the Sessions of this Workspace.
    pub fn all_snapshots(&self) -> Result<Vec<SnapshotRow>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {COLS} FROM snapshots WHERE session IN
             (SELECT id FROM sessions WHERE workspace = ?1) ORDER BY session, kind DESC"
        ))?;
        let rows = stmt.query_map([workspace_key_of(&self.ws)], from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Takes the end snapshot of every ended Session that has a start snapshot but no end
    /// snapshot yet, and logs it. Returns how many lines were written. Git failures are logged
    /// as `snapshot_failed`, so a Session is tried once.
    ///
    /// At `let event = KilnEvent::SnapshotFailed`: The folder left git since the start (or is
    /// gone): record why.
    pub(super) fn end_snapshots(&self, dirs: &Dirs) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "SELECT id, cwd FROM sessions
             WHERE workspace = ?1 AND state = 'ended'
               AND EXISTS (SELECT 1 FROM snapshots s WHERE s.session = sessions.id
                           AND s.kind = 'start' AND s.commit_id <> '')
               AND NOT EXISTS (SELECT 1 FROM snapshots e WHERE e.session = sessions.id
                               AND e.kind = 'end')",
        )?;
        let todo: Vec<(String, String)> = stmt
            .query_map([workspace_key_of(&self.ws)], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut written = 0;
        for (id, cwd) in todo {
            let log = dirs.events_dir().join(format!("{id}.jsonl"));
            match snapshot::record(&log, &id, SnapKind::End, Path::new(&cwd)) {
                Recorded::NotARepo => {
                    let event = KilnEvent::SnapshotFailed {
                        kind: SnapKind::End,
                        error: format!("{cwd} is no longer in a git repository"),
                    };
                    let _ = crate::events::append_line(
                        &log,
                        &crate::events::kiln_line(&id, OffsetDateTime::now_utc(), &event),
                    );
                    written += 1;
                }
                Recorded::Taken(_) | Recorded::Failed(_) => written += 1,
            }
        }
        Ok(written)
    }

    /// Drops the snapshots of Sessions that ended more than `older_than` ago: their refs are
    /// deleted (git may then collect the objects) and their rows removed. Running Sessions are
    /// never pruned. The event log keeps the lines, so a rebuild brings the rows back; the next
    /// prune removes them again.
    ///
    /// At `if common.is_dir() && …`: A repository that is gone has nothing to clean.
    pub fn prune_snapshots(&self, older_than: Duration) -> Result<PruneReport> {
        let cutoff = OffsetDateTime::now_utc() - older_than;
        let mut report = PruneReport::default();
        for s in self.sessions()? {
            let when = s.ended_at.or(s.last_event_at).unwrap_or(s.started_at);
            if s.state != SessionState::Ended || when > cutoff {
                continue;
            }
            let rows = self.snapshots(&s.id)?;
            if rows.is_empty() {
                continue;
            }
            for row in rows.iter().filter(|r| r.is_ok()) {
                let common = Path::new(&row.common);
                if common.is_dir() && snapshot::delete_ref(common, &s.id, row.kind).is_ok() {
                    report.refs += 1;
                }
            }
            self.conn
                .execute("DELETE FROM snapshots WHERE session = ?1", [&s.id])?;
            report.sessions += 1;
        }
        Ok(report)
    }
}
