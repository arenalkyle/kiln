//! The Ticket graph (Phase 60): Tickets as nodes with a status, joined by "child of" and
//! "blocked by" edges. Pure: the caller hands in what it knows about Sessions, Ghosts and pull
//! requests.

pub mod layout;

use std::collections::{BTreeMap, BTreeSet};

use crate::ghost::stage::Stage;
use crate::ticket::{State, Ticket, TicketId};

/// Where a Ticket stands. Ordered: of several that fit, the greatest counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// Not started, or blocked by another Ticket.
    #[default]
    NotStarted,
    /// An agent works on it.
    Working,
    /// Code done, waiting for review.
    Review,
    /// Stuck until the user acts.
    NeedsYou,
    Failed,
    /// Merged or done.
    Done,
}

/// A Session bound to a Ticket, a Ghost's or an ordinary one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub ticket: TicketId,
    /// The Session has not ended.
    pub live: bool,
    /// It waits for the user.
    pub waiting: bool,
}

/// A Ticket's Ghost run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ghost {
    pub ticket: TicketId,
    pub stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullState {
    Open,
    Merged,
    /// Closed without a merge; says nothing about the Ticket.
    Closed,
}

/// A pull request made for a Ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    pub ticket: TicketId,
    pub number: u64,
    pub state: PullState,
}

/// What the graph is made from.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sources<'a> {
    pub tickets: &'a [Ticket],
    pub agents: &'a [Agent],
    pub ghosts: &'a [Ghost],
    pub pulls: &'a [Pull],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: TicketId,
    pub title: String,
    pub status: Status,
    /// Unfinished Tickets that block this one.
    pub blockers: Vec<TicketId>,
    /// The newest pull request's number.
    pub pull: Option<u64>,
    /// An edge at this node was cut to break a cycle.
    pub in_cycle: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeKind {
    /// `from` is a child of `to`.
    ChildOf,
    /// `from` is blocked by `to`.
    BlockedBy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub kind: EdgeKind,
    pub from: TicketId,
    pub to: TicketId,
    /// It closes a cycle: neither laid out nor followed.
    pub cut: bool,
}

/// One line of the tree, in pre-order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// Index into [`Graph::nodes`].
    pub node: usize,
    pub depth: usize,
    pub has_children: bool,
    /// The Ticket and everything below it is done, so the branch starts folded.
    pub finished: bool,
}

/// Nodes in Ticket ID order, and the edges between them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

impl Graph {
    pub fn build(sources: Sources) -> Self {
        let mut tickets: BTreeMap<&TicketId, &Ticket> = BTreeMap::new();
        for ticket in sources.tickets {
            tickets.entry(&ticket.id).or_insert(ticket);
        }
        let index: BTreeMap<&TicketId, usize> = tickets.keys().copied().zip(0..).collect();
        let mut nodes: Vec<Node> = tickets
            .values()
            .map(|t| Node {
                id: t.id.clone(),
                title: t.title.clone(),
                status: match t.state {
                    State::Done => Status::Done,
                    State::NotStarted | State::InProgress => Status::NotStarted,
                },
                blockers: Vec::new(),
                pull: None,
                in_cycle: false,
            })
            .collect();

        let mut raise = |id: &TicketId, status: Status| {
            if let Some(&at) = index.get(id) {
                nodes[at].status = nodes[at].status.max(status);
            }
        };
        for agent in sources.agents.iter().filter(|a| a.live) {
            let status = if agent.waiting {
                Status::NeedsYou
            } else {
                Status::Working
            };
            raise(&agent.ticket, status);
        }
        for ghost in sources.ghosts {
            let status = match ghost.stage {
                Stage::Investigating
                | Stage::Implementing
                | Stage::Testing
                | Stage::Reviewing
                | Stage::Fixing => Status::Working,
                Stage::Waiting => Status::NeedsYou,
                Stage::PrOpen => Status::Review,
                Stage::Failed => Status::Failed,
                Stage::Merged => Status::Done,
            };
            raise(&ghost.ticket, status);
        }
        for pull in sources.pulls {
            match pull.state {
                PullState::Open => raise(&pull.ticket, Status::Review),
                PullState::Merged => raise(&pull.ticket, Status::Done),
                PullState::Closed => {}
            }
        }
        for pull in sources.pulls {
            if let Some(&at) = index.get(&pull.ticket) {
                nodes[at].pull = nodes[at].pull.max(Some(pull.number));
            }
        }

        let mut parents: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut blocked: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (at, ticket) in tickets.values().enumerate() {
            if let Some(&parent) = ticket.parent.as_ref().and_then(|p| index.get(p)) {
                parents.insert((at, parent));
            }
            for other in &ticket.blocks {
                if let Some(&held) = index.get(other) {
                    blocked.insert((held, at));
                }
            }
            for other in &ticket.legacy_blocked_by {
                if let Some(&blocker) = index.get(other) {
                    blocked.insert((at, blocker));
                }
            }
        }

        for &(held, blocker) in &blocked {
            if nodes[blocker].status != Status::Done {
                let id = nodes[blocker].id.clone();
                nodes[held].blockers.push(id);
            }
        }

        let mut edges = Vec::with_capacity(parents.len() + blocked.len());
        for (kind, pairs) in [(EdgeKind::ChildOf, parents), (EdgeKind::BlockedBy, blocked)] {
            let cut = back_edges(nodes.len(), &pairs);
            for (from, to) in pairs {
                let cut = cut.contains(&(from, to));
                if cut {
                    nodes[from].in_cycle = true;
                    nodes[to].in_cycle = true;
                }
                edges.push(Edge {
                    kind,
                    from: nodes[from].id.clone(),
                    to: nodes[to].id.clone(),
                    cut,
                });
            }
        }
        Self { nodes, edges }
    }

    /// The tree: each parent without a parent that has open work, and all below it.
    pub fn tree(&self) -> Vec<Row> {
        let index: BTreeMap<&TicketId, usize> = self.nodes.iter().map(|n| &n.id).zip(0..).collect();
        let mut children = vec![Vec::new(); self.nodes.len()];
        let mut has_parent = vec![false; self.nodes.len()];
        for edge in &self.edges {
            if edge.kind == EdgeKind::ChildOf && !edge.cut {
                let (child, parent) = (index[&edge.from], index[&edge.to]);
                children[parent].push(child);
                has_parent[child] = true;
            }
        }

        let mut rows = Vec::new();
        for root in 0..self.nodes.len() {
            if has_parent[root] || children[root].is_empty() {
                continue;
            }
            let start = rows.len();
            let mut stack = vec![(root, 0)];
            while let Some((node, depth)) = stack.pop() {
                rows.push(Row {
                    node,
                    depth,
                    has_children: !children[node].is_empty(),
                    finished: self.nodes[node].status == Status::Done,
                });
                stack.extend(children[node].iter().rev().map(|&c| (c, depth + 1)));
            }
            // Backwards, so that a row's descendants are settled before it is.
            let mut open_at_depth: Vec<bool> = Vec::new();
            for row in rows[start..].iter_mut().rev() {
                let below = open_at_depth.len() > row.depth + 1 && open_at_depth[row.depth + 1];
                open_at_depth.truncate(row.depth + 1);
                open_at_depth.resize(row.depth + 1, false);
                row.finished &= !below;
                open_at_depth[row.depth] |= !row.finished;
            }
            if rows[start].finished {
                rows.truncate(start);
            }
        }
        rows
    }
}

/// The edges that close a cycle, found by a depth-first walk in node order.
fn back_edges(nodes: usize, edges: &BTreeSet<(usize, usize)>) -> BTreeSet<(usize, usize)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Open,
        Closed,
    }
    let mut next = vec![Vec::new(); nodes];
    for &(from, to) in edges {
        next[from].push(to);
    }
    let mut marks = vec![Mark::New; nodes];
    let mut back = BTreeSet::new();
    for start in 0..nodes {
        if marks[start] != Mark::New {
            continue;
        }
        marks[start] = Mark::Open;
        let mut stack = vec![(start, 0)];
        while let Some((node, at)) = stack.pop() {
            let Some(&to) = next[node].get(at) else {
                marks[node] = Mark::Closed;
                continue;
            };
            stack.push((node, at + 1));
            match marks[to] {
                Mark::New => {
                    marks[to] = Mark::Open;
                    stack.push((to, 0));
                }
                Mark::Open => {
                    back.insert((node, to));
                }
                Mark::Closed => {}
            }
        }
    }
    back
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> TicketId {
        TicketId::parse(s).unwrap()
    }

    fn ticket(s: &str, parent: Option<&str>, state: State) -> Ticket {
        let mut t = Ticket::new(id(s), "t");
        t.state = state;
        t.parent = parent.map(id);
        t
    }

    fn open(s: &str, parent: Option<&str>) -> Ticket {
        ticket(s, parent, State::NotStarted)
    }

    fn node<'a>(graph: &'a Graph, s: &str) -> &'a Node {
        graph.nodes.iter().find(|n| n.id == id(s)).unwrap()
    }

    fn lines(graph: &Graph) -> Vec<(String, usize, bool)> {
        graph
            .tree()
            .iter()
            .map(|r| (graph.nodes[r.node].id.to_string(), r.depth, r.finished))
            .collect()
    }

    #[test]
    fn each_status_and_the_greatest_counts() {
        let tickets = [ticket("kiln-1", None, State::InProgress)];
        let agent = |live, waiting| Agent {
            ticket: id("kiln-1"),
            live,
            waiting,
        };
        let ghost = |stage| Ghost {
            ticket: id("kiln-1"),
            stage,
        };
        let pull = |number, state| Pull {
            ticket: id("kiln-1"),
            number,
            state,
        };
        let status = |agents: &[Agent], ghosts: &[Ghost], pulls: &[Pull]| {
            Graph::build(Sources {
                tickets: &tickets,
                agents,
                ghosts,
                pulls,
            })
            .nodes[0]
                .status
        };

        assert_eq!(status(&[], &[], &[]), Status::NotStarted);
        assert_eq!(status(&[agent(false, true)], &[], &[]), Status::NotStarted);
        assert_eq!(status(&[agent(true, false)], &[], &[]), Status::Working);
        for stage in [
            Stage::Investigating,
            Stage::Implementing,
            Stage::Testing,
            Stage::Reviewing,
            Stage::Fixing,
        ] {
            assert_eq!(status(&[], &[ghost(stage)], &[]), Status::Working);
        }
        let waiting = [agent(true, false), agent(true, true)];
        assert_eq!(status(&waiting, &[], &[]), Status::NeedsYou);
        assert_eq!(status(&[], &[ghost(Stage::Waiting)], &[]), Status::NeedsYou);
        let open = [pull(4, PullState::Open)];
        assert_eq!(status(&[agent(true, false)], &[], &open), Status::Review);
        assert_eq!(status(&waiting, &[], &open), Status::NeedsYou);
        assert_eq!(status(&[], &[ghost(Stage::PrOpen)], &[]), Status::Review);
        assert_eq!(
            status(&waiting, &[ghost(Stage::Failed)], &open),
            Status::Failed
        );
        assert_eq!(
            status(&[], &[ghost(Stage::Failed)], &[pull(4, PullState::Merged)]),
            Status::Done
        );
        assert_eq!(status(&[], &[ghost(Stage::Merged)], &[]), Status::Done);
        assert_eq!(
            status(&[], &[], &[pull(4, PullState::Closed)]),
            Status::NotStarted
        );

        let done = [ticket("kiln-1", None, State::Done)];
        let graph = Graph::build(Sources {
            tickets: &done,
            ghosts: &[ghost(Stage::Failed)],
            pulls: &[pull(9, PullState::Open), pull(3, PullState::Closed)],
            ..Sources::default()
        });
        assert_eq!(graph.nodes[0].status, Status::Done);
        assert_eq!(graph.nodes[0].pull, Some(9));
    }

    #[test]
    fn a_deep_tree_is_listed_and_finished_branches_are_marked() {
        let mut tickets = vec![open("kiln-1", None)];
        let mut last = "kiln-1".to_owned();
        for _ in 0..200 {
            let child = format!("{last}.1");
            tickets.push(open(&child, Some(&last)));
            last = child;
        }
        tickets.push(ticket("kiln-1.2", Some("kiln-1"), State::Done));
        tickets.push(ticket("kiln-1.2.1", Some("kiln-1.2"), State::Done));
        tickets.push(ticket("kiln-1.3", Some("kiln-1"), State::Done));
        tickets.push(open("kiln-1.3.1", Some("kiln-1.3")));
        // Nothing open: left out. No children: not a parent.
        tickets.push(ticket("kiln-2", None, State::Done));
        tickets.push(ticket("kiln-2.1", Some("kiln-2"), State::Done));
        tickets.push(open("kiln-3", None));

        let graph = Graph::build(Sources {
            tickets: &tickets,
            ..Sources::default()
        });
        let rows = lines(&graph);
        assert_eq!(rows.len(), 205);
        assert_eq!(rows[200], (last, 200, false));
        assert_eq!(
            rows[201..],
            [
                ("kiln-1.2".to_owned(), 1, true),
                ("kiln-1.2.1".to_owned(), 2, true),
                ("kiln-1.3".to_owned(), 1, false),
                ("kiln-1.3.1".to_owned(), 2, false),
            ]
        );
    }

    #[test]
    fn a_blocker_in_another_tree_blocks_until_done() {
        let mut blocker = open("kiln-1.1", Some("kiln-1"));
        blocker.blocks.push(id("kiln-2.1"));
        let mut held = open("kiln-2.1", Some("kiln-2"));
        held.legacy_blocked_by.push(id("kiln-1.1"));
        held.legacy_blocked_by.push(id("kiln-99"));
        let mut tickets = [open("kiln-1", None), blocker, open("kiln-2", None), held];
        let build = |tickets: &[Ticket]| {
            Graph::build(Sources {
                tickets,
                ..Sources::default()
            })
        };

        let graph = build(&tickets);
        assert_eq!(node(&graph, "kiln-2.1").blockers, [id("kiln-1.1")]);
        let edges: Vec<_> = graph
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::BlockedBy)
            .collect();
        assert_eq!(edges.len(), 1);
        assert_eq!(
            (&edges[0].from, &edges[0].to, edges[0].cut),
            (&id("kiln-2.1"), &id("kiln-1.1"), false)
        );

        tickets[1].state = State::Done;
        assert!(node(&build(&tickets), "kiln-2.1").blockers.is_empty());
    }

    #[test]
    fn cycles_are_cut_and_marked() {
        let mut a = open("kiln-1", Some("kiln-3"));
        a.blocks.push(id("kiln-2"));
        let mut b = open("kiln-2", Some("kiln-1"));
        b.blocks.push(id("kiln-1"));
        let c = open("kiln-3", Some("kiln-2"));
        let own = open("kiln-4", Some("kiln-4"));
        let graph = Graph::build(Sources {
            tickets: &[a, b, c, own],
            ..Sources::default()
        });

        let cut = |kind| {
            graph
                .edges
                .iter()
                .filter(|e| e.kind == kind && e.cut)
                .count()
        };
        assert_eq!(cut(EdgeKind::ChildOf), 2);
        assert_eq!(cut(EdgeKind::BlockedBy), 1);
        assert!(node(&graph, "kiln-4").in_cycle);
        assert_eq!(graph.tree().len(), 3);
    }
}
