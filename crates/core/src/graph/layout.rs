//! Places the boxes of one Ticket and its sub-Tickets (60.2): a row per level, a parent over
//! its sub-Tickets, each row ordered so that few lines cross. Pure, and the order comes from the
//! edges alone, so a change of status moves nothing sideways.

use std::collections::{BTreeMap, HashMap};

use super::{EdgeKind, Graph};
use crate::layout::Direction;
use crate::ticket::TicketId;

pub const BOX_WIDTH: f32 = 240.0;
pub const BOX_HEIGHT: f32 = 68.0;
/// The pull request's box under its Ticket, and its distance from it.
pub const PULL_HEIGHT: f32 = 28.0;
pub const PULL_GAP: f32 = 4.0;
/// Between two boxes of a row.
pub const COLUMN_GAP: f32 = 24.0;
/// Between two rows, where the lines run.
pub const ROW_GAP: f32 = 48.0;
/// How often the rows are reordered in search of fewer crossings.
const SWEEPS: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub id: TicketId,
    /// 0 is the Ticket the graph is of.
    pub level: usize,
    pub x: f32,
    pub y: f32,
    /// The whole slot: the box, what it has grown by, and the pull request's box.
    pub height: f32,
}

/// A line between two placed boxes, by their index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub kind: EdgeKind,
    /// The parent, or the blocker.
    pub from: usize,
    /// The sub-Ticket, or the blocked one.
    pub to: usize,
}

/// Boxes in reading order: row by row, each from left to right.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placement {
    pub boxes: Vec<Placed>,
    pub lines: Vec<Line>,
    pub width: f32,
    pub height: f32,
}

/// The Tickets below the root, as indices: 0 is the root, a parent comes before its children.
struct Tree {
    ids: Vec<TicketId>,
    children: Vec<Vec<usize>>,
    parent: Vec<Option<usize>>,
    level: Vec<usize>,
    /// Blocker and blocked.
    blocks: Vec<(usize, usize)>,
}

impl Tree {
    fn new(graph: &Graph, root: &TicketId) -> Option<Self> {
        graph.nodes.iter().find(|n| n.id == *root)?;
        let mut below: HashMap<&TicketId, Vec<&TicketId>> = HashMap::new();
        for edge in &graph.edges {
            if edge.kind == EdgeKind::ChildOf && !edge.cut {
                below.entry(&edge.to).or_default().push(&edge.from);
            }
        }
        let mut tree = Self {
            ids: vec![root.clone()],
            children: vec![Vec::new()],
            parent: vec![None],
            level: vec![0],
            blocks: Vec::new(),
        };
        let mut at = 0;
        while at < tree.ids.len() {
            for &child in below.get(&tree.ids[at]).into_iter().flatten() {
                let index = tree.ids.len();
                tree.ids.push(child.clone());
                tree.children.push(Vec::new());
                tree.parent.push(Some(at));
                tree.level.push(tree.level[at] + 1);
                tree.children[at].push(index);
            }
            at += 1;
        }
        let index: HashMap<&TicketId, usize> = tree.ids.iter().zip(0..).collect();
        tree.blocks = graph
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::BlockedBy && !e.cut)
            .filter_map(|e| Some((*index.get(&e.to)?, *index.get(&e.from)?)))
            .collect();
        Some(tree)
    }

    /// The left edge of every box: a parent is centred over its children, and no two branches
    /// share a column.
    fn columns(&self) -> Vec<f32> {
        #[cfg(test)]
        tests::COLUMNS_CALLS.set(tests::COLUMNS_CALLS.get() + 1);
        let count = self.ids.len();
        let mut wide = vec![BOX_WIDTH; count];
        let row = |wide: &[f32], children: &[usize]| {
            children.iter().map(|&c| wide[c] + COLUMN_GAP).sum::<f32>() - COLUMN_GAP
        };
        for at in (0..count).rev() {
            if !self.children[at].is_empty() {
                wide[at] = row(&wide, &self.children[at]).max(BOX_WIDTH);
            }
        }
        let mut left = vec![0.0; count];
        let mut x = vec![0.0; count];
        for at in 0..count {
            x[at] = left[at] + (wide[at] - BOX_WIDTH) / 2.0;
            if self.children[at].is_empty() {
                continue;
            }
            let mut next = left[at] + (wide[at] - row(&wide, &self.children[at])) / 2.0;
            for &child in &self.children[at] {
                left[child] = next;
                next += wide[child] + COLUMN_GAP;
            }
        }
        for at in (0..count).rev() {
            if let [first, .., last] = self.children[at][..] {
                x[at] = (x[first] + x[last]) / 2.0;
            } else if let [only] = self.children[at][..] {
                x[at] = x[only];
            }
        }
        x
    }

    /// Pairs of lines that cross, each line straight from box to box.
    fn crossings(&self, x: &[f32]) -> usize {
        let point = |i: usize| (x[i], self.level[i] as f32);
        let tree = self
            .parent
            .iter()
            .enumerate()
            .filter_map(|(child, p)| Some(((*p)?, child)));
        let lines: Vec<_> = self
            .blocks
            .iter()
            .copied()
            .chain(tree)
            .map(|(a, b)| (a, b, point(a), point(b)))
            .collect();
        let side = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
            (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
        };
        let mut found = 0;
        for (i, &(a, b, p, q)) in lines.iter().enumerate().take(self.blocks.len()) {
            for &(c, d, r, s) in &lines[i + 1..] {
                let shared = a == c || a == d || b == c || b == d;
                let apart = p.0.max(q.0) <= r.0.min(s.0) || r.0.max(s.0) <= p.0.min(q.0);
                if !shared
                    && !apart
                    && side(p, q, r) * side(p, q, s) < 0.0
                    && side(r, s, p) * side(r, s, q) < 0.0
                {
                    found += 1;
                }
            }
        }
        found
    }

    /// Reorders siblings towards what they are blocked by or block, and keeps the order with the
    /// fewest crossings.
    fn order(&mut self) -> Vec<f32> {
        let mut x = self.columns();
        if self.blocks.is_empty() {
            return x;
        }
        let mut best = (self.crossings(&x), self.children.clone());
        let deepest = self.level.iter().max().copied().unwrap_or(0);
        for depth in (0..SWEEPS).flat_map(|_| 0..deepest) {
            if best.0 == 0 {
                break;
            }
            let mut pull: BTreeMap<usize, (f32, f32)> = BTreeMap::new();
            for &(a, b) in &self.blocks {
                let (mut a_up, mut b_up) = (a, b);
                while a_up != b_up {
                    let (from, other) = if self.level[a_up] >= self.level[b_up] {
                        (a_up, b)
                    } else {
                        (b_up, a)
                    };
                    let sum = pull.entry(from).or_default();
                    *sum = (sum.0 + x[other], sum.1 + 1.0);
                    if from == a_up {
                        a_up = self.parent[a_up].unwrap_or(0);
                    } else {
                        b_up = self.parent[b_up].unwrap_or(0);
                    }
                }
            }
            for (at, children) in self.children.iter_mut().enumerate() {
                if self.level[at] == depth {
                    let key = |i: usize| pull.get(&i).map_or(x[i], |(sum, n)| sum / n);
                    children.sort_by(|&a, &b| key(a).total_cmp(&key(b)));
                }
            }
            x = self.columns();
            let found = self.crossings(&x);
            if found < best.0 {
                best = (found, self.children.clone());
            }
        }
        self.children = best.1;
        self.columns()
    }
}

/// Places `root` and everything below it. `grown` is what a box has grown by, `pull` whether it
/// has a pull request's box under it. Empty when `root` is not in the graph.
pub fn place(graph: &Graph, root: &TicketId, grown: impl Fn(&TicketId) -> f32) -> Placement {
    let Some(mut tree) = Tree::new(graph, root) else {
        return Placement::default();
    };
    let x = tree.order();
    let pulls: HashMap<&TicketId, bool> = graph
        .nodes
        .iter()
        .map(|n| (&n.id, n.pull.is_some()))
        .collect();
    let heights: Vec<f32> = tree
        .ids
        .iter()
        .map(|id| {
            let pull = if pulls[id] {
                PULL_GAP + PULL_HEIGHT
            } else {
                0.0
            };
            BOX_HEIGHT + grown(id).max(0.0) + pull
        })
        .collect();
    let levels = tree.level.iter().max().map_or(0, |&l| l + 1);
    let mut tallest = vec![0.0_f32; levels];
    for (at, &height) in heights.iter().enumerate() {
        tallest[tree.level[at]] = tallest[tree.level[at]].max(height);
    }
    let mut top = vec![0.0; levels];
    for level in 1..levels {
        top[level] = top[level - 1] + tallest[level - 1] + ROW_GAP;
    }

    let mut order: Vec<usize> = (0..tree.ids.len()).collect();
    order.sort_by(|&a, &b| {
        tree.level[a]
            .cmp(&tree.level[b])
            .then(x[a].total_cmp(&x[b]))
    });
    let mut new_index = vec![0; order.len()];
    for (new, &old) in order.iter().enumerate() {
        new_index[old] = new;
    }
    let boxes: Vec<Placed> = order
        .iter()
        .map(|&at| Placed {
            id: tree.ids[at].clone(),
            level: tree.level[at],
            x: x[at],
            y: top[tree.level[at]],
            height: heights[at],
        })
        .collect();
    let children = tree.parent.iter().enumerate().filter_map(|(child, p)| {
        Some(Line {
            kind: EdgeKind::ChildOf,
            from: new_index[(*p)?],
            to: new_index[child],
        })
    });
    let blocks = tree.blocks.iter().map(|&(a, b)| Line {
        kind: EdgeKind::BlockedBy,
        from: new_index[a],
        to: new_index[b],
    });
    Placement {
        lines: children.chain(blocks).collect(),
        width: x.iter().fold(0.0_f32, |w, &x| w.max(x + BOX_WIDTH)),
        height: top[levels - 1] + tallest[levels - 1],
        boxes,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub level: usize,
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

pub fn blocker_path(boxes: &[Slot], from: usize, to: usize) -> Vec<(f32, f32)> {
    let (from, to) = (boxes[from], boxes[to]);
    let lane = ROW_GAP / 4.0;
    let row = |level: usize| boxes.iter().filter(move |b| b.level == level);
    if from.level == to.level {
        let under = row(from.level).fold(0.0_f32, |low, b| low.max(b.y + b.height)) + lane;
        let (a, b) = (from.x + BOX_WIDTH * 0.75, to.x + BOX_WIDTH * 0.25);
        return vec![
            (a, from.y + from.height),
            (a, under),
            (b, under),
            (b, to.y + to.height),
        ];
    }
    let blocker_below = from.level > to.level;
    let (upper, lower, out, into) = if blocker_below {
        (to, from, 0.25, 0.75)
    } else {
        (from, to, 0.75, 0.25)
    };
    let end = lower.x + BOX_WIDTH * into;
    let mut at = upper.x + BOX_WIDTH * out;
    let mut path = vec![(at, upper.y + upper.height)];
    for level in upper.level + 1..lower.level {
        let Some(top) = row(level).map(|b| b.y).reduce(f32::min) else {
            continue;
        };
        let free = |x: f32| row(level).all(|b| x < b.x || x > b.x + BOX_WIDTH);
        let next = row(level)
            .flat_map(|b| [b.x - COLUMN_GAP / 2.0, b.x + BOX_WIDTH + COLUMN_GAP / 2.0])
            .chain([end])
            .filter(|&x| free(x))
            .min_by(|a, b| (a - end).abs().total_cmp(&(b - end).abs()))
            .unwrap_or(end);
        path.extend([(at, top - lane), (next, top - lane)]);
        at = next;
    }
    path.extend([(at, lower.y - lane), (end, lower.y - lane), (end, lower.y)]);
    path.dedup();
    if blocker_below {
        path.reverse();
    }
    path
}

impl Placement {
    /// The box an arrow key leads to from box `from`: left and right along the row, up to the
    /// parent, down to the first sub-Ticket.
    pub fn step(&self, from: usize, direction: Direction) -> Option<usize> {
        let level = self.boxes.get(from)?.level;
        let in_row = |at: usize| (self.boxes.get(at)?.level == level).then_some(at);
        let mut family = self.lines.iter().filter(|l| l.kind == EdgeKind::ChildOf);
        match direction {
            Direction::Left => in_row(from.checked_sub(1)?),
            Direction::Right => in_row(from + 1),
            Direction::Up => family.find(|l| l.to == from).map(|l| l.from),
            Direction::Down => family.filter(|l| l.from == from).map(|l| l.to).min(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::graph::Sources;
    use crate::ticket::Ticket;

    thread_local! {
        pub(super) static COLUMNS_CALLS: Cell<usize> = const { Cell::new(0) };
    }

    fn id(n: usize) -> TicketId {
        TicketId::parse(&format!("kiln-{}", n + 1)).unwrap()
    }

    /// Ticket `n` under `parents[n - 1]`, Ticket 0 the root; `blocks` are blocker and blocked.
    fn graph(parents: &[usize], blocks: &[(usize, usize)]) -> Graph {
        let mut tickets: Vec<Ticket> = (0..=parents.len())
            .map(|n| Ticket::new(id(n), "Part"))
            .collect();
        for (child, &parent) in parents.iter().enumerate() {
            tickets[child + 1].parent = Some(id(parent));
        }
        for &(blocker, blocked) in blocks {
            tickets[blocker].blocks.push(id(blocked));
        }
        Graph::build(Sources {
            tickets: &tickets,
            ..Sources::default()
        })
    }

    fn row(placement: &Placement, level: usize) -> Vec<String> {
        placement
            .boxes
            .iter()
            .filter(|b| b.level == level)
            .map(|b| b.id.to_string())
            .collect()
    }

    /// A small linear congruential generator, so that every run draws the same graphs.
    fn below(seed: &mut u64, limit: usize) -> usize {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (*seed >> 33) as usize % limit
    }

    #[test]
    fn no_two_boxes_overlap_in_any_graph() {
        let mut seed = 7;
        for _ in 0..300 {
            let count = 1 + below(&mut seed, 40);
            let parents: Vec<usize> = (0..count).map(|n| below(&mut seed, n + 1)).collect();
            let blocks: Vec<(usize, usize)> = (0..below(&mut seed, 12))
                .map(|_| (below(&mut seed, count + 1), below(&mut seed, count + 1)))
                .collect();
            let grown: Vec<f32> = (0..=count)
                .map(|_| below(&mut seed, 4) as f32 * 90.0)
                .collect();
            let graph = graph(&parents, &blocks);
            let placed = place(&graph, &id(0), |t| grown[t.numbers()[0] as usize - 1]);
            assert_eq!(placed.boxes.len(), count + 1);
            for (i, a) in placed.boxes.iter().enumerate() {
                assert!(a.x >= 0.0 && a.x + BOX_WIDTH <= placed.width);
                assert!(a.y + a.height <= placed.height);
                for b in &placed.boxes[i + 1..] {
                    let apart_x = a.x + BOX_WIDTH <= b.x || b.x + BOX_WIDTH <= a.x;
                    let apart_y = a.y + a.height <= b.y || b.y + b.height <= a.y;
                    assert!(apart_x || apart_y, "{a:?} over {b:?}");
                }
            }
        }
    }

    #[test]
    fn rows_are_levels_with_the_parent_over_its_sub_tickets() {
        let placed = place(&graph(&[0, 0, 1, 1], &[]), &id(0), |_| 0.0);
        assert_eq!(row(&placed, 0), ["kiln-1"]);
        assert_eq!(row(&placed, 1), ["kiln-2", "kiln-3"]);
        assert_eq!(row(&placed, 2), ["kiln-4", "kiln-5"]);
        let x: Vec<f32> = placed.boxes.iter().map(|b| b.x).collect();
        assert_eq!(x[1], (x[3] + x[4]) / 2.0);
        assert_eq!(x[0], (x[1] + x[2]) / 2.0);
        assert_eq!(
            place(&graph(&[0], &[]), &id(9), |_| 0.0),
            Placement::default()
        );
    }

    #[test]
    fn a_row_is_ordered_so_that_blocker_lines_do_not_cross() {
        let graph = graph(&[0, 0, 1, 1], &[(3, 2)]);
        let placed = place(&graph, &id(0), |_| 0.0);
        let near_first = row(&placed, 1)[0] == "kiln-3";
        let wanted = if near_first {
            ["kiln-4", "kiln-5"]
        } else {
            ["kiln-5", "kiln-4"]
        };
        assert_eq!(row(&placed, 2), wanted);
        assert_eq!(placed, place(&graph, &id(0), |_| 0.0));
    }

    #[test]
    fn status_moves_nothing_and_growing_only_pushes_down() {
        let mut graph = graph(&[0, 0, 1], &[(2, 3)]);
        let before = place(&graph, &id(0), |_| 0.0);
        for node in &mut graph.nodes {
            node.status = crate::graph::Status::Done;
            node.blockers.clear();
        }
        assert_eq!(place(&graph, &id(0), |_| 0.0), before);

        let grown = place(&graph, &id(0), |t| if *t == id(1) { 100.0 } else { 0.0 });
        for (a, b) in before.boxes.iter().zip(&grown.boxes) {
            assert_eq!((&a.id, a.x), (&b.id, b.x));
            assert_eq!(b.y - a.y, if a.level > 1 { 100.0 } else { 0.0 });
        }
    }

    #[test]
    fn arrows_go_from_box_to_box() {
        let placed = place(&graph(&[0, 0, 1, 1], &[]), &id(0), |_| 0.0);
        assert_eq!(placed.step(0, Direction::Down), Some(1));
        assert_eq!(placed.step(1, Direction::Right), Some(2));
        assert_eq!(placed.step(2, Direction::Left), Some(1));
        assert_eq!(placed.step(1, Direction::Down), Some(3));
        assert_eq!(placed.step(4, Direction::Up), Some(1));
        assert_eq!(placed.step(2, Direction::Right), None);
        assert_eq!(placed.step(0, Direction::Up), None);
    }

    #[test]
    fn a_blocker_line_runs_between_the_boxes() {
        let slot = |level, x, y, height| Slot {
            level,
            x,
            y,
            height,
        };
        let boxes = [
            slot(0, 132.0, 0.0, 68.0),
            slot(1, 0.0, 116.0, 68.0),
            slot(1, 264.0, 116.0, 68.0),
            slot(2, 0.0, 232.0, 68.0),
        ];
        assert_eq!(
            blocker_path(&boxes, 0, 3),
            [
                (312.0, 68.0),
                (312.0, 104.0),
                (-12.0, 104.0),
                (-12.0, 220.0),
                (60.0, 220.0),
                (60.0, 232.0),
            ]
        );
        assert_eq!(
            blocker_path(&boxes, 3, 0),
            [
                (180.0, 232.0),
                (180.0, 220.0),
                (252.0, 220.0),
                (252.0, 104.0),
                (192.0, 104.0),
                (192.0, 68.0),
            ]
        );
        let row = [
            slot(1, 0.0, 116.0, 68.0),
            slot(1, 264.0, 116.0, 250.0),
            slot(1, 528.0, 116.0, 68.0),
        ];
        assert_eq!(
            blocker_path(&row, 0, 2),
            [
                (180.0, 184.0),
                (180.0, 378.0),
                (588.0, 378.0),
                (588.0, 184.0)
            ]
        );
    }

    #[test]
    fn two_hundred_tickets_are_placed_in_a_bounded_number_of_passes() {
        let parents: Vec<usize> = (0..199).map(|n| n / 5).collect();
        let blocks: Vec<(usize, usize)> = (1..40).map(|n| (n * 3, n * 5)).collect();
        let graph = graph(&parents, &blocks);
        COLUMNS_CALLS.set(0);
        assert_eq!(place(&graph, &id(0), |_| 0.0).boxes.len(), 200);
        let calls = COLUMNS_CALLS.get();
        assert!(calls <= 18, "{calls}");
    }
}
