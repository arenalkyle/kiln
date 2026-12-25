//! What Ghosts may start on: Tickets the user allowed, that nothing blocks and whose repository
//! is known. A Ticket with sub-Tickets is not a unit of work itself; its sub-Tickets are, each
//! with the user's own approval.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use time::OffsetDateTime;

use crate::dirs::Dirs;
use crate::error::Result;
use crate::index::{Index, IndexedTicket};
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
    /// The Ticket whose branch this one starts from, while that one is not merged.
    pub below: Option<String>,
    /// The parent Ticket, where the repository puts its sub-Tickets into one pull request.
    pub group: Option<String>,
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
    /// Allowed Tickets without a run that wait for another Ticket: the first one in the way.
    pub held: BTreeMap<String, String>,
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

/// Whether a run's work is on its branch, checked and reviewed, for another to start from. On a
/// shared branch that is so before the pull request, which waits for the others of the branch.
fn carries(settings: &Settings, run: &super::stage::Run) -> bool {
    use super::stage::Todo;
    let shared = settings
        .repos
        .iter()
        .any(|r| r.path == run.repo && r.one_pr);
    !run.failed && (run.todo == Todo::Watch || shared && run.todo == Todo::OpenPr)
}

/// `None` while `ticket` is blocked. A sub-Ticket may start from the branch of a sibling of the
/// same repository that only waits to be merged: then it says which one. Two such branches
/// cannot both be started from, unless all sub-Tickets share one.
fn stacked(
    index: &Index,
    settings: &Settings,
    known: &BTreeMap<String, super::stage::Run>,
    ticket: &IndexedTicket,
    repo: &Path,
) -> Result<Option<Option<String>>> {
    let mut below = Vec::new();
    for blocker in index.blockers(&ticket.id)? {
        if blocker.state == State::Done {
            continue;
        }
        let id = blocker.id.to_string();
        let sibling = ticket.parent.is_some() && blocker.parent == ticket.parent;
        match known.get(&id) {
            Some(run) if sibling && run.repo == repo && carries(settings, run) => {
                if !run.merged {
                    below.push(id);
                }
            }
            _ => return Ok(None),
        }
    }
    let shared = settings.repos.iter().any(|r| r.path == repo && r.one_pr);
    if below.len() > 1 && !shared {
        return Ok(None);
    }
    Ok(Some(below.pop()))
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
        let repo = &known[ticket].repo;
        if stacked(&index, settings, known, &found, repo)?.is_none() {
            queue.blocked.insert(ticket.clone());
        }
    }
    let mut open = index.ready()?;
    for run in known.values().filter(|r| carries(settings, r)) {
        let Some(parent) = index.resolve(&run.ticket).ok().and_then(|t| t.parent) else {
            continue;
        };
        for child in index.children(&parent)? {
            if child.state == State::NotStarted && !open.iter().any(|t| t.id == child.id) {
                open.push(child);
            }
        }
    }
    for found in open {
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
        let Some(below) = stacked(&index, settings, known, &found, &repo.path)? else {
            if let Some(first) = index
                .blockers(&found.id)?
                .into_iter()
                .find(|b| b.state != State::Done)
            {
                queue.held.insert(id, first.id.to_string());
            }
            continue;
        };
        let one_pr = settings
            .repos
            .iter()
            .any(|r| r.path == repo.path && r.one_pr);
        let group = found
            .parent
            .as_ref()
            .filter(|_| one_pr)
            .map(ToString::to_string);
        queue.ready.push(Candidate {
            ticket: id,
            priority: found.priority,
            created: found.created,
            account: account_for(settings, &repo.path),
            repo: repo.path,
            below: below.filter(|_| group.is_none()),
            group,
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
            below: None,
            group: None,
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
