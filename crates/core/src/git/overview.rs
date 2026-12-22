//! What the diff panel shows (7.2): a Ticket's Sessions with their diffs and its whole-Ticket
//! diff, and the patch behind one diff tab. Everything here runs git, so callers keep it off the
//! UI thread.

use std::collections::HashMap;

use super::diff;
use super::patch::{self, FilePatch};
use super::report::{RepoDiff, SessionDiff, session_diff, ticket_diff};
use crate::error::Result;
use crate::index::Index;
use crate::layout::DiffTarget;
use crate::repos;
use crate::session::SessionRecord;

/// One Session of the panel.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    pub record: SessionRecord,
    pub diff: SessionDiff,
}

impl SessionRow {
    /// Changed files; `None` when the Session has no diff (not a repository, no snapshot).
    pub fn file_count(&self) -> Option<usize> {
        match &self.diff {
            SessionDiff::Diff(d) => Some(d.files.len()),
            _ => None,
        }
    }

    pub fn repo_diff(&self) -> Option<&RepoDiff> {
        match &self.diff {
            SessionDiff::Diff(d) => Some(d),
            _ => None,
        }
    }
}

/// A Ticket's Sessions (newest first) and its whole-Ticket diff, one per repository.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overview {
    pub ticket: Option<String>,
    pub sessions: Vec<SessionRow>,
    pub whole: Vec<RepoDiff>,
}

/// `reuse` holds earlier diffs by Session: those of ended Sessions with a final diff are kept
/// instead of asking git again.
pub type Reuse = HashMap<String, SessionDiff>;

fn row(index: &Index, record: SessionRecord, reuse: &Reuse) -> Result<SessionRow> {
    let ended = record.state == crate::session::SessionState::Ended;
    let diff = match reuse.get(&record.id) {
        Some(d @ SessionDiff::Diff(rd)) if ended && !rd.live => d.clone(),
        _ => session_diff(index, &record)?,
    };
    Ok(SessionRow { record, diff })
}

/// The overview of a Ticket (or External ticket) by ID.
pub fn ticket_overview(index: &Index, ticket: &str, reuse: &Reuse) -> Result<Overview> {
    let mut records: Vec<SessionRecord> = index
        .sessions()?
        .into_iter()
        .filter(|s| {
            s.binding
                .id()
                .is_some_and(|id| id.eq_ignore_ascii_case(ticket))
        })
        .collect();
    records.sort_by_key(|a| std::cmp::Reverse(a.started_at));
    let sessions = records
        .into_iter()
        .map(|r| row(index, r, reuse))
        .collect::<Result<Vec<_>>>()?;
    Ok(Overview {
        ticket: Some(ticket.to_owned()),
        sessions,
        whole: ticket_diff(index, ticket)?,
    })
}

/// The overview of a Session that belongs to no Ticket (Scratch): just that Session.
pub fn session_overview(index: &Index, record: SessionRecord, reuse: &Reuse) -> Result<Overview> {
    Ok(Overview {
        ticket: None,
        sessions: vec![row(index, record, reuse)?],
        whole: Vec::new(),
    })
}

/// A patch loaded for a diff tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchLoad {
    Patch {
        patch: FilePatch,
        /// The patch is "so far": a live snapshot of a running Session.
        live: bool,
        /// Sizes before and after, for a binary file.
        sizes: (Option<u64>, Option<u64>),
        /// Root of the repository, so the file can be opened from `repo/file`.
        repo: String,
        /// The file's path in the patch (new path).
        file: String,
    },
    /// Why there is nothing to show.
    Unavailable(String),
}

/// The patch of a repository diff (the sidebar's "open as tab"), which needs no index; `None`
/// for a Session or Ticket target.
pub fn load_range_patch(target: &DiffTarget) -> Result<Option<PatchLoad>> {
    let (None, None, Some(repo), Some(from)) =
        (&target.session, &target.ticket, &target.repo, &target.from)
    else {
        return Ok(None);
    };
    let root = std::path::Path::new(repo);
    let ends = repos::Ends {
        from: from.clone(),
        to: target.to.clone(),
    };
    let files = repos::files(root, &ends)?;
    let Some(file) = files.iter().find(|f| f.change.path == target.file) else {
        return Ok(Some(PatchLoad::Unavailable(format!(
            "{} is not changed in this diff",
            target.file
        ))));
    };
    let parsed = patch::parse(&repos::patch(root, &ends, file, diff::FULL_CONTEXT)?);
    Ok(Some(PatchLoad::Patch {
        patch: parsed,
        live: ends.to.is_none(),
        sizes: (None, None),
        repo: repo.clone(),
        file: target.file.clone(),
    }))
}

/// Loads the patch a diff tab shows, with the whole file as context so the viewer can collapse
/// and expand unchanged lines.
pub fn load_patch(index: &Index, target: &DiffTarget) -> Result<PatchLoad> {
    if let Some(load) = load_range_patch(target)? {
        return Ok(load);
    }
    let diffs: Vec<RepoDiff> = match (&target.session, &target.ticket) {
        (Some(session), _) => {
            let record = index.session(session)?;
            match session_diff(index, &record)? {
                SessionDiff::Diff(d) => vec![d],
                SessionDiff::NotARepo => {
                    return Ok(PatchLoad::Unavailable("not a git repo".into()));
                }
                SessionDiff::NoSnapshot(why) => return Ok(PatchLoad::Unavailable(why)),
            }
        }
        (None, Some(ticket)) => ticket_diff(index, ticket)?,
        (None, None) => return Ok(PatchLoad::Unavailable("no Session or Ticket".into())),
    };
    let Some(d) = diffs
        .iter()
        .filter(|d| target.repo.as_deref().is_none_or(|r| r == d.repo))
        .find(|d| diff::find(&d.files, &target.file).is_some())
    else {
        return Ok(PatchLoad::Unavailable(format!(
            "{} is not changed in this diff",
            target.file
        )));
    };
    let text = d
        .patch_with_context(&target.file, Some(diff::FULL_CONTEXT))?
        .unwrap_or_default();
    let parsed = patch::parse(&text);
    let sizes = if parsed.binary {
        d.sizes(&target.file)
    } else {
        (None, None)
    };
    Ok(PatchLoad::Patch {
        patch: parsed,
        live: d.live,
        sizes,
        repo: d.repo.clone(),
        file: target.file.clone(),
    })
}
