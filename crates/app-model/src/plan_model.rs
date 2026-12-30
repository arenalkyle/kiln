//! What the Plan panel lists (ADR-0033): the plan Ticket, then its phases in number order.

use std::path::PathBuf;

use kiln_core::plan::Plan;
use kiln_core::ticket::Criterion;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub heading: String,
    /// The Ticket file its criteria are in.
    pub path: PathBuf,
    /// The current phase.
    pub current: bool,
    /// The plan Ticket's own criteria in the first section, a phase's in the others.
    pub criteria: Vec<Criterion>,
    /// The phase's file could not be read.
    pub unreadable: bool,
}

pub fn sections(plan: &Plan) -> Vec<Section> {
    let top = Section {
        heading: plan.title.clone(),
        path: plan.path.clone(),
        current: false,
        criteria: plan.criteria.clone(),
        unreadable: false,
    };
    let phases = plan.phases.iter().enumerate().map(|(i, p)| Section {
        heading: format!("Phase {}: {}", i + 1, p.title),
        current: plan.current == Some(i),
        path: p.path.clone(),
        criteria: p.criteria.clone(),
        unreadable: p.unreadable,
    });
    std::iter::once(top).chain(phases).collect()
}

#[cfg(test)]
mod tests {
    use kiln_core::plan::Phase;
    use kiln_core::ticket::{State, TicketId, criteria};

    use super::*;

    fn id(text: &str) -> TicketId {
        text.parse().expect("an id")
    }

    fn list(lines: &str) -> Vec<Criterion> {
        criteria(&format!("## Acceptance criteria\n{lines}\n"))
    }

    #[test]
    fn the_plans_own_criteria_come_before_its_phases() {
        let plan = Plan {
            id: id("kiln-1"),
            title: "Big".into(),
            path: "kiln-1.md".into(),
            criteria: list("- [ ] all"),
            phases: vec![
                Phase {
                    id: id("kiln-1.2"),
                    title: "First".into(),
                    path: "First.md".into(),
                    state: State::Done,
                    criteria: list("- [x] a"),
                    unreadable: false,
                },
                Phase {
                    id: id("kiln-1.10"),
                    title: "Second".into(),
                    path: "Second.md".into(),
                    state: State::Done,
                    criteria: Vec::new(),
                    unreadable: true,
                },
            ],
            current: Some(1),
        };
        let unreadable: Vec<_> = sections(&plan).iter().map(|s| s.unreadable).collect();
        assert_eq!(unreadable, [false, false, true]);
        let got: Vec<_> = sections(&plan)
            .into_iter()
            .map(|s| (s.heading, s.current, s.criteria.len()))
            .collect();
        assert_eq!(
            got,
            [
                ("Big".into(), false, 1),
                ("Phase 1: First".into(), false, 1),
                ("Phase 2: Second".into(), true, 0),
            ]
        );
    }
}
