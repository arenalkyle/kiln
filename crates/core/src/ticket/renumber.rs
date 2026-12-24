//! Duplicate-ID renumbering (docs/FORMATS.md, "Duplicate IDs").

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use super::{Ticket, TicketId, allocate_top, now_utc};
use crate::error::{Error, Result};
use crate::workspace::Workspace;

const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// One Ticket that was given a new ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renumbered {
    pub old: TicketId,
    pub new: TicketId,
    pub from: PathBuf,
    pub to: PathBuf,
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Next free child ID of `parent`, recording it in `known`.
fn next_child(
    parent: &TicketId,
    known: &mut HashSet<TicketId>,
    ws: &Workspace,
) -> Result<TicketId> {
    let mut n = known
        .iter()
        .filter(|id| id.parent().as_ref() == Some(parent))
        .filter_map(|id| id.numbers().last().copied())
        .max()
        .unwrap_or(0);
    loop {
        n = n.checked_add(1).ok_or_else(|| Error::Parse {
            path: ws.tickets_dir(),
            message: "child number overflow".to_owned(),
        })?;
        let id = parent.child(n)?;
        if !known.contains(&id) && !ws.tickets_dir().join(format!("{id}.md")).exists() {
            known.insert(id.clone());
            return Ok(id);
        }
    }
}

/// Next free top-level ID from the counter, skipping IDs already taken.
fn next_top(known: &mut HashSet<TicketId>, ws: &Workspace) -> Result<TicketId> {
    loop {
        let id = allocate_top(ws)?;
        if !known.contains(&id) && !ws.tickets_dir().join(format!("{id}.md")).exists() {
            known.insert(id.clone());
            return Ok(id);
        }
    }
}

/// Finds Tickets that share an ID and renumbers all but one of each group, under the Workspace
/// lock. Files that fail to parse are ignored. Returns what changed (empty when no duplicates).
///
/// Rules: the Ticket with the earliest `created` keeps the ID (tie: smaller file name). Each other
/// Ticket gets a fresh ID from the counter (children: the next free child number of their
/// parent), its file is renamed to `tickets/<new id>.md`, its `id` key is updated and a comment
/// records the change. A renumbered Ticket whose parent was itself renumbered follows it: its ID
/// is allocated under the new parent and its `parent` key is rewritten. No other Ticket is
/// touched; references to the duplicated ID elsewhere keep pointing at the Ticket that kept it.
///
/// At `dups.sort_by(|a, b|`: Shallow IDs first so a child can follow its renumbered parent.
pub fn renumber_duplicates(ws: &Workspace) -> Result<Vec<Renumbered>> {
    let _lock = ws.lock(LOCK_TIMEOUT)?;
    let dir = ws.tickets_dir();
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io("read", &dir, e)),
    };
    let mut tickets: Vec<(PathBuf, Ticket)> = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| Error::io("read", &dir, e))?.path();
        let name = file_name(&path);
        if name.starts_with('.') || !name.ends_with(".md") {
            continue;
        }
        if let Ok(ticket) = Ticket::read(&path) {
            tickets.push((path, ticket));
        }
    }
    let mut known: HashSet<TicketId> = tickets.iter().map(|(_, t)| t.id.clone()).collect();
    let mut groups: HashMap<TicketId, Vec<usize>> = HashMap::new();
    for (i, (_, t)) in tickets.iter().enumerate() {
        groups.entry(t.id.clone()).or_default().push(i);
    }
    let mut dups: Vec<(TicketId, Vec<usize>)> =
        groups.into_iter().filter(|(_, g)| g.len() > 1).collect();
    dups.sort_by(|a, b| {
        a.0.numbers()
            .len()
            .cmp(&b.0.numbers().len())
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut moved: HashMap<TicketId, Vec<TicketId>> = HashMap::new();
    let mut out = Vec::new();
    for (id, mut members) in dups {
        members.sort_by(|&a, &b| {
            let (pa, ta) = &tickets[a];
            let (pb, tb) = &tickets[b];
            ta.created
                .cmp(&tb.created)
                .then_with(|| file_name(pa).cmp(&file_name(pb)))
        });
        for (rank, &i) in members.iter().enumerate().skip(1) {
            let id_parent = id.parent();
            let followed = id_parent
                .as_ref()
                .and_then(|p| moved.get(p))
                .and_then(|list| list.get(rank - 1).or(list.last()))
                .cloned();
            let new_parent = followed.clone().or(id_parent.clone());
            let new = match &new_parent {
                Some(p) => next_child(p, &mut known, ws)?,
                None => next_top(&mut known, ws)?,
            };
            let (old_path, ticket) = &mut tickets[i];
            ticket.id = new.clone();
            if followed.is_some() && ticket.parent == id_parent {
                ticket.parent = new_parent;
            }
            ticket.updated = now_utc();
            let text = format!("renumbered from {id} to {new}: duplicate ID after sync");
            ticket.add_comment(now_utc(), "kiln", &text)?;
            let to = dir.join(format!("{new}.md"));
            ticket.save(&to)?;
            fs::remove_file(&*old_path).map_err(|e| Error::io("remove", &*old_path, e))?;
            moved.entry(id.clone()).or_default().push(new.clone());
            out.push(Renumbered {
                old: id.clone(),
                new,
                from: old_path.clone(),
                to,
            });
        }
    }
    Ok(out)
}
