//! Taking a Ticket over from its Ghost and giving it back (59.2). The user's holds are their own
//! file beside the director's state, so that whoever directs, now or after a restart, reads them,
//! and so that nothing the director saves can drop one. Writing takes a lock: do it off the UI
//! thread.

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
    /// The holds by Ticket, by the canonical key of their Workspace.
    taken: BTreeMap<String, BTreeMap<String, Hold>>,
}

#[derive(Default, Serialize, Deserialize)]
struct Hold {
    /// The Session the Ticket was taken over in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    /// Given back, and no director has gone on from the worktree yet.
    #[serde(default)]
    released: bool,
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
    tickets(dirs, ws, false)
}

/// The Tickets of `ws` given back that no director has gone on from.
pub(super) fn released(dirs: &Dirs, ws: &Workspace) -> Result<BTreeSet<String>> {
    tickets(dirs, ws, true)
}

fn of(dirs: &Dirs, ws: &Workspace) -> Result<BTreeMap<String, Hold>> {
    let mut holds = load(dirs)?;
    Ok(holds
        .taken
        .remove(&workspace_key_of(ws))
        .unwrap_or_default())
}

fn tickets(dirs: &Dirs, ws: &Workspace, released: bool) -> Result<BTreeSet<String>> {
    let own = of(dirs, ws)?.into_iter();
    Ok(own
        .filter(|(_, h)| h.released == released)
        .map(|(ticket, _)| ticket)
        .collect())
}

/// The Session of each Ticket of `ws` the user holds, by Ticket.
pub fn links(dirs: &Dirs, ws: &Workspace) -> Result<BTreeMap<String, String>> {
    let own = of(dirs, ws)?.into_iter();
    Ok(own
        .filter(|(_, h)| !h.released)
        .filter_map(|(ticket, h)| Some((ticket, h.session?)))
        .collect())
}

fn change(
    dirs: &Dirs,
    ws: &Workspace,
    edit: impl FnOnce(&mut BTreeMap<String, Hold>),
) -> Result<()> {
    let _lock = lock(dirs)?;
    let mut holds = load(dirs)?;
    holds.v = VERSION;
    edit(holds.taken.entry(workspace_key_of(ws)).or_default());
    holds.taken.retain(|_, t| !t.is_empty());
    let text = serde_json::to_string(&holds).map_err(|e| Error::Session(e.to_string()))?;
    write_atomic(&file(dirs), text.as_bytes())
}

/// The director starts nothing for `ticket` from here on, and ends its running step after the
/// tool call it is in.
pub fn take_over(dirs: &Dirs, ws: &Workspace, ticket: &str) -> Result<()> {
    change(dirs, ws, |own| {
        own.entry(ticket.to_owned()).or_default().released = false;
    })
}

/// Records that `ticket` is taken over in `session`. Nothing for a Ticket that is not held.
pub fn link(dirs: &Dirs, ws: &Workspace, ticket: &str, session: &str) -> Result<()> {
    change(dirs, ws, |own| {
        if let Some(hold) = own.get_mut(ticket).filter(|h| !h.released) {
            hold.session = Some(session.to_owned());
        }
    })
}

/// Lets the director, this one or the next, go on from what is in the worktree.
pub fn give_back(dirs: &Dirs, ws: &Workspace, ticket: &str) -> Result<()> {
    change(dirs, ws, |own| {
        if let Some(hold) = own.get_mut(ticket) {
            *hold = Hold {
                session: None,
                released: true,
            };
        }
    })
}

/// Forgets a give-back the director has gone on from.
pub(super) fn gone_on(dirs: &Dirs, ws: &Workspace, ticket: &str) -> Result<()> {
    change(dirs, ws, |own| {
        if own.get(ticket).is_some_and(|h| h.released) {
            own.remove(ticket);
        }
    })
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

/// Why no conversation may be opened in `worktree`: it would load `.claude` files that are not as
/// committed.
pub fn takeover_refusal(dirs: &Dirs, worktree: &Path) -> Result<Option<String>> {
    Ok(match super::claude_files_changed(dirs, worktree)? {
        super::ClaudeFiles::AsCommitted => None,
        super::ClaudeFiles::Unsafe(why) => Some(why),
        super::ClaudeFiles::Changed { hooks } => {
            let what = if hooks.is_empty() {
                "The .claude folder".to_owned()
            } else {
                hooks.join(", ")
            };
            Some(format!(
                "{what} changed since the branch started, and a conversation there would load it."
            ))
        }
    })
}
