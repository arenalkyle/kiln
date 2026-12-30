//! The plan of a Session: a parent Ticket, its sub-Tickets as phases and their acceptance
//! criteria as sub-phases (ADR-0033). Read from the Ticket files on every call.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::index::{Index, IndexedTicket};
use crate::session::Binding;
use crate::ticket::{Criterion, State, Ticket, TicketId, criteria};

/// A sub-Ticket of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phase {
    pub id: TicketId,
    pub title: String,
    pub path: PathBuf,
    pub state: State,
    pub criteria: Vec<Criterion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The parent Ticket, or the only Ticket of a plan made of criteria alone.
    pub id: TicketId,
    pub title: String,
    pub path: PathBuf,
    /// The plan Ticket's own criteria.
    pub criteria: Vec<Criterion>,
    /// In number order, Done ones included.
    pub phases: Vec<Phase>,
    /// Index in `phases`: the Session's own sub-Ticket, else the first that is not Done, else the
    /// last. `None` without phases.
    pub current: Option<usize>,
}

impl Plan {
    /// Shows a tick written to the Ticket at `path` before the plan is read again.
    pub fn set_ticked(&mut self, path: &Path, n: usize, ticked: bool) {
        let phases = self.phases.iter_mut().map(|p| (&p.path, &mut p.criteria));
        for (at, list) in std::iter::once((&self.path, &mut self.criteria)).chain(phases) {
            if at == path
                && let Some(c) = n.checked_sub(1).and_then(|i| list.get_mut(i))
            {
                c.ticked = ticked;
            }
        }
    }

    pub fn has_criteria(&self) -> bool {
        !self.criteria.is_empty() || self.phases.iter().any(|p| !p.criteria.is_empty())
    }

    /// The marker text: `Phase 3 of 8 · 2 of 5`, the phase alone without criteria, or `2 of 5`
    /// for criteria without phases.
    pub fn marker(&self) -> String {
        let ticked = |list: &[Criterion]| {
            let done = list.iter().filter(|c| c.ticked).count();
            format!("{done} of {}", list.len())
        };
        let Some((at, phase)) = self.current.and_then(|i| Some((i, self.phases.get(i)?))) else {
            return ticked(&self.criteria);
        };
        let mut out = format!("Phase {} of {}", at + 1, self.phases.len());
        if !phase.criteria.is_empty() {
            out.push_str(" · ");
            out.push_str(&ticked(&phase.criteria));
        }
        out
    }
}

/// The Ticket with exactly this ID (`resolve` alone also takes a prefix of another).
fn exact(index: &Index, id: &str) -> Result<Option<IndexedTicket>> {
    match index.resolve(id) {
        Ok(t) => Ok(Some(t).filter(|t| t.id.to_string().eq_ignore_ascii_case(id))),
        Err(Error::TicketNotFound(_) | Error::AmbiguousTicketId { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The plan a Session with `binding` shows: its Ticket's parent's if it has one, else its own.
/// `None` for Scratch and External Sessions, and for a Ticket without parent, sub-Tickets or
/// criteria. The index must be synced.
pub fn plan_for(index: &Index, binding: &Binding) -> Result<Option<Plan>> {
    let Binding::Ticket(id) = binding else {
        return Ok(None);
    };
    let Some(own) = exact(index, id)? else {
        return Ok(None);
    };
    let parent = match &own.parent {
        Some(p) => exact(index, &p.to_string())?,
        None => None,
    };
    let top = parent.as_ref().unwrap_or(&own);
    let mut children = index.children(&top.id)?;
    children.sort_by(|a, b| a.id.cmp(&b.id));
    let phases = children
        .into_iter()
        .map(|c| {
            Ok(Phase {
                criteria: criteria(Ticket::read(&c.path)?.body()),
                id: c.id,
                title: c.title,
                path: c.path,
                state: c.state,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let own_criteria = criteria(Ticket::read(&top.path)?.body());
    if phases.is_empty() && own_criteria.is_empty() {
        return Ok(None);
    }
    let current = phases
        .iter()
        .position(|p| p.id == own.id)
        .or_else(|| phases.iter().position(|p| p.state != State::Done))
        .or_else(|| phases.len().checked_sub(1));
    Ok(Some(Plan {
        id: top.id.clone(),
        title: top.title.clone(),
        path: top.path.clone(),
        criteria: own_criteria,
        phases,
        current,
    }))
}
