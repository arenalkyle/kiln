//! Taking a Ticket over from its Ghost and giving it back (59.2). The user's holds are their own
//! file beside the director's state, so that whoever directs, now or after a restart, reads them,
//! and so that nothing the director saves can drop one. Call everything here off the UI thread.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::director::{State, load_state_of, undirected};
use super::stage::Run;
use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::session::workspace_key_of;
use crate::settings::write_atomic;
use crate::workspace::Workspace;

const VERSION: u64 = 1;

#[derive(Default, Serialize, Deserialize)]
struct Holds {
    v: u64,
    /// The Tickets held, by the canonical key of their Workspace.
    taken: BTreeMap<String, BTreeSet<String>>,
}

fn file(dirs: &Dirs) -> PathBuf {
    dirs.usage_file().with_file_name("ghosts-taken.json")
}

fn load(dirs: &Dirs) -> Result<Holds> {
    let path = file(dirs);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Holds::default()),
        Err(e) => return Err(Error::io("read", &path, e)),
    };
    match serde_json::from_str::<Holds>(&text) {
        Ok(holds) if holds.v == VERSION => Ok(holds),
        _ => Err(Error::Parse {
            path,
            message: "written by another version of Kiln, or broken".to_owned(),
        }),
    }
}

/// Held while the file is read and written again.
fn lock(dirs: &Dirs) -> Result<File> {
    let path = file(dirs).with_extension("lock");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
    }
    let lock = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&path)
        .map_err(|e| Error::io("open", &path, e))?;
    lock.lock().map_err(|e| Error::io("lock", &path, e))?;
    Ok(lock)
}

/// The Tickets of `ws` the user holds. An unreadable file is an error, never "none".
pub fn taken(dirs: &Dirs, ws: &Workspace) -> Result<BTreeSet<String>> {
    let mut holds = load(dirs)?;
    Ok(holds
        .taken
        .remove(&workspace_key_of(ws))
        .unwrap_or_default())
}

fn change(dirs: &Dirs, ws: &Workspace, ticket: &str, hold: bool) -> Result<()> {
    let _lock = lock(dirs)?;
    let mut holds = load(dirs)?;
    holds.v = VERSION;
    let own = holds.taken.entry(workspace_key_of(ws)).or_default();
    if hold {
        own.insert(ticket.to_owned());
    } else {
        own.remove(ticket);
    }
    holds.taken.retain(|_, t| !t.is_empty());
    let text = serde_json::to_string(&holds).map_err(|e| Error::Session(e.to_string()))?;
    write_atomic(&file(dirs), text.as_bytes())
}

/// The director starts nothing for `ticket` from here on, and ends its running step after the
/// tool call it is in.
pub fn take_over(dirs: &Dirs, ws: &Workspace, ticket: &str) -> Result<()> {
    change(dirs, ws, ticket, true)
}

/// Lets the director go on from what is in the worktree.
pub fn give_back(dirs: &Dirs, ws: &Workspace, ticket: &str) -> Result<()> {
    change(dirs, ws, ticket, false)
}

/// The Tickets nothing is done for while the user holds `taken`: those, and every run that works
/// in the same worktree or group.
pub fn held(state: &State, taken: &BTreeSet<String>) -> BTreeSet<String> {
    let mut held = taken.clone();
    for own in taken.iter().filter_map(|t| state.runs.get(t)) {
        held.extend(
            state
                .runs
                .values()
                .filter(|r| {
                    (!own.worktree.as_os_str().is_empty() && r.worktree == own.worktree)
                        || (own.group.is_some() && r.group == own.group)
                })
                .map(|r| r.ticket.clone()),
        );
    }
    held
}

/// The run of a held Ticket once no step can be working in its worktree: the director saw the
/// hold and its steps ended, or nobody directs. `None` until then.
pub fn ready(dirs: &Dirs, ws: &Workspace, ticket: &str) -> Result<Option<Run>> {
    let (state, _) = load_state_of(dirs, ws)?;
    let run = state
        .runs
        .get(ticket)
        .ok_or_else(|| Error::Session(format!("{ticket} has no Ghost")))?;
    if undirected(dirs) {
        return Ok(Some(run.clone()));
    }
    let held = held(&state, &BTreeSet::from([ticket.to_owned()]));
    let busy = held
        .iter()
        .any(|t| state.runs.get(t).is_some_and(|r| r.running));
    Ok((run.taken && !busy).then(|| run.clone()))
}

/// Why no conversation may be opened in `worktree`: the same reasons no step would run there.
pub fn takeover_refusal(dirs: &Dirs, worktree: &Path) -> Result<Option<String>> {
    if let Some(why) = super::claude_files_changed(dirs, worktree)? {
        return Ok(Some(why));
    }
    Ok(super::committed_hooks(worktree).map(|name| {
        format!("{name} of this repository has Claude hooks, which a Ghost could have changed.")
    }))
}
