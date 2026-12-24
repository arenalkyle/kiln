//! What Ghosts may start on: Tickets the user allowed, that nothing blocks and whose repository
//! is known. A Ticket with sub-Tickets is not a unit of work itself; its sub-Tickets are, each
//! with the user's own approval.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use time::OffsetDateTime;

use crate::dirs::Dirs;
use crate::error::Result;
use crate::index::Index;
use crate::settings::Settings;
use crate::ticket::{
    Priority, State, Ticket, is_agent_ready_label, is_agent_ready_with, resolve_repo,
};
use crate::workspace::Workspace;

use super::account_for;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub ticket: String,
    pub priority: Option<Priority>,
    pub created: OffsetDateTime,
    /// The account of the repository's folder; `None` is the first.
    pub account: Option<String>,
    pub repo: PathBuf,
}

/// The Tickets as the queue sees them now.
#[derive(Debug, Clone, Default)]
pub struct Queue {
    /// What may start, first first.
    pub ready: Vec<Candidate>,
    /// Which of the asked Tickets the user still allows.
    pub allowed: BTreeSet<String>,
    /// Which of the asked Tickets an open Ticket blocks.
    pub blocked: BTreeSet<String>,
}

fn rank(priority: Option<Priority>) -> u8 {
    match priority {
        Some(Priority::Urgent) => 0,
        Some(Priority::High) => 1,
        Some(Priority::Medium) => 2,
        Some(Priority::Low) => 3,
        None => 4,
    }
}

/// By priority, then age.
pub fn order(candidates: &mut [Candidate]) {
    candidates.sort_by(|a, b| {
        (rank(a.priority), a.created, &a.ticket).cmp(&(rank(b.priority), b.created, &b.ticket))
    });
}

/// Reads the queue. `known` are the Tickets that already have a run.
pub fn read(
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    known: &BTreeMap<String, super::stage::Run>,
) -> Result<Queue> {
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    let mut queue = Queue::default();
    for ticket in known.keys() {
        let Ok(found) = index.resolve(ticket) else {
            continue;
        };
        let file = Ticket::read(&found.path)?;
        if is_agent_ready_with(dirs, ws, &file, &settings.repos) {
            queue.allowed.insert(ticket.clone());
        }
        if index
            .blockers(&found.id)?
            .iter()
            .any(|b| b.state != State::Done)
        {
            queue.blocked.insert(ticket.clone());
        }
    }
    for found in index.ready()? {
        let id = found.id.to_string();
        if known.contains_key(&id) || !found.labels.iter().any(|l| is_agent_ready_label(l)) {
            continue;
        }
        if !index.children(&found.id)?.is_empty() {
            continue;
        }
        let Ok(file) = Ticket::read(&found.path) else {
            continue;
        };
        if !is_agent_ready_with(dirs, ws, &file, &settings.repos) {
            continue;
        }
        let Some((value, _)) = index.repo_of(&found.id)? else {
            continue;
        };
        let Ok(repo) = resolve_repo(&settings.repos, &value) else {
            continue;
        };
        queue.ready.push(Candidate {
            ticket: id,
            priority: found.priority,
            created: found.created,
            account: account_for(settings, &repo.path),
            repo: repo.path,
        });
    }
    order(&mut queue.ready);
    Ok(queue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_priority_then_age() {
        let c = |ticket: &str, priority, age: i64| Candidate {
            ticket: ticket.into(),
            priority,
            created: OffsetDateTime::from_unix_timestamp(age).unwrap(),
            account: None,
            repo: PathBuf::new(),
        };
        let mut all = vec![
            c("none", None, 1),
            c("young", Some(Priority::High), 9),
            c("low", Some(Priority::Low), 1),
            c("old", Some(Priority::High), 2),
            c("urgent", Some(Priority::Urgent), 9),
        ];
        order(&mut all);
        let names: Vec<&str> = all.iter().map(|c| c.ticket.as_str()).collect();
        assert_eq!(names, ["urgent", "old", "young", "low", "none"]);
    }
}
