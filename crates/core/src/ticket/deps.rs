//! Dependencies and Ready. Only `blocks` (and legacy `blockedBy`) hold a Ticket back.

use std::collections::HashSet;

use super::{State, Ticket, TicketId};

/// IDs of Tickets held back by an unfinished blocker present in `tickets`.
/// A blocker that is not in `tickets` holds nothing back.
fn held_back(tickets: &[Ticket]) -> HashSet<&TicketId> {
    let unfinished: HashSet<&TicketId> = tickets
        .iter()
        .filter(|t| t.state != State::Done)
        .map(|t| &t.id)
        .collect();
    let mut held = HashSet::new();
    for blocker in tickets.iter().filter(|t| t.state != State::Done) {
        held.extend(blocker.blocks.iter());
    }
    for ticket in tickets {
        if ticket
            .legacy_blocked_by
            .iter()
            .any(|blocker| unfinished.contains(blocker))
        {
            held.insert(&ticket.id);
        }
    }
    held
}

/// Ready: Not Started and no unfinished blocker within `tickets`.
pub fn is_ready(ticket: &Ticket, tickets: &[Ticket]) -> bool {
    ticket.state == State::NotStarted && !held_back(tickets).contains(&ticket.id)
}

/// Every Ready ticket in `tickets`, in input order.
pub fn ready(tickets: &[Ticket]) -> Vec<&Ticket> {
    let held = held_back(tickets);
    tickets
        .iter()
        .filter(|t| t.state == State::NotStarted && !held.contains(&t.id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> TicketId {
        TicketId::parse(s).unwrap()
    }

    fn ticket(s: &str, state: State) -> Ticket {
        let mut t = Ticket::new(id(s), "t");
        t.state = state;
        t
    }

    fn ready_ids(tickets: &[Ticket]) -> Vec<String> {
        ready(tickets).iter().map(|t| t.id.to_string()).collect()
    }

    #[test]
    fn no_blockers_is_ready() {
        let tickets = [ticket("kiln-1", State::NotStarted)];
        assert_eq!(ready_ids(&tickets), ["kiln-1"]);
        assert!(is_ready(&tickets[0], &tickets));
    }

    #[test]
    fn unfinished_blocker_holds_back_and_done_blocker_does_not() {
        let mut a = ticket("kiln-1", State::NotStarted);
        a.blocks.push(id("kiln-2"));
        let b = ticket("kiln-2", State::NotStarted);
        assert_eq!(ready_ids(&[a.clone(), b.clone()]), ["kiln-1"]);

        a.state = State::Done;
        assert_eq!(ready_ids(&[a.clone(), b.clone()]), ["kiln-2"]);
    }

    #[test]
    fn in_progress_blocker_holds_back() {
        let mut a = ticket("kiln-1", State::InProgress);
        a.blocks.push(id("kiln-2"));
        let b = ticket("kiln-2", State::NotStarted);
        assert!(!is_ready(&b, &[a, b.clone()]));
    }

    #[test]
    fn missing_blocker_does_not_hold_back() {
        let mut b = ticket("kiln-2", State::NotStarted);
        b.legacy_blocked_by.push(id("kiln-99"));
        assert_eq!(ready_ids(&[b]), ["kiln-2"]);
    }

    #[test]
    fn legacy_blocked_by_is_an_incoming_edge() {
        let x = ticket("TIX-3", State::NotStarted);
        let mut y = ticket("TIX-7", State::NotStarted);
        y.legacy_blocked_by.push(id("TIX-3"));
        assert_eq!(ready_ids(&[x.clone(), y.clone()]), ["TIX-3"]);

        let mut done = x;
        done.state = State::Done;
        assert_eq!(ready_ids(&[done, y]), ["TIX-7"]);
    }

    #[test]
    fn parent_and_discovered_from_never_block() {
        let parent = ticket("kiln-1", State::NotStarted);
        let mut child = ticket("kiln-1.1", State::NotStarted);
        child.parent = Some(id("kiln-1"));
        let mut found = ticket("kiln-5", State::NotStarted);
        found.discovered_from.push(id("kiln-1.1"));
        assert_eq!(
            ready_ids(&[parent, child, found]),
            ["kiln-1", "kiln-1.1", "kiln-5"]
        );
    }

    #[test]
    fn only_not_started_tickets_are_ready() {
        let tickets = [
            ticket("kiln-1", State::InProgress),
            ticket("kiln-2", State::Done),
        ];
        assert!(ready(&tickets).is_empty());
    }
}
