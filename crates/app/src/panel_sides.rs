//! Which column of the main window sits where, from `[panel_sides]` and what is open. Pure.

use kiln_core::settings::{PanelSides, Side};
use kiln_core::ui_state::SIDEBAR_MIN_WIDTH;

/// What the terminals keep while panels are open.
pub const TERMINAL_MIN: f32 = 480.0;
/// The resize handle of the Tickets and diff panels.
pub const DIVIDER: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// The Session bar.
    Sessions,
    Tickets,
    Diff,
    Todo,
    Ghosts,
}

/// The order on either side, from the window's edge towards the terminals.
const OUTER_FIRST: [Panel; 5] = [
    Panel::Sessions,
    Panel::Tickets,
    Panel::Diff,
    Panel::Todo,
    Panel::Ghosts,
];

impl Panel {
    fn side(self, sides: &PanelSides) -> Side {
        match self {
            Self::Sessions => sides.sessions,
            Self::Tickets => sides.tickets,
            Self::Diff => sides.diff,
            Self::Todo => sides.todo,
            Self::Ghosts => sides.ghosts,
        }
    }

    /// The width of its resize handle; 0 where it has none.
    pub fn divider(self) -> f32 {
        match self {
            Self::Tickets | Self::Diff => DIVIDER,
            Self::Sessions | Self::Todo | Self::Ghosts => 0.0,
        }
    }

    /// Its name in `ui.json`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sessions => "sessions",
            Self::Tickets => "tickets",
            Self::Diff => "diff",
            Self::Todo => "todo",
            Self::Ghosts => "ghosts",
        }
    }
}

/// The panels that open and close, the one opened longest ago first: `saved` names them as far as
/// it knows them, and the rest count as older than those.
pub fn opening_order(saved: &[String]) -> Vec<Panel> {
    let mut known = Vec::new();
    for name in saved {
        if let Some(&p) = OUTER_FIRST[1..].iter().find(|p| p.name() == name)
            && !known.contains(&p)
        {
            known.push(p);
        }
    }
    let mut order: Vec<Panel> = OUTER_FIRST[1..]
        .iter()
        .copied()
        .filter(|p| !known.contains(p))
        .collect();
    order.append(&mut known);
    order
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    pub panel: Panel,
    pub width: f32,
}

/// The columns on each side of the terminals, outermost first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Columns {
    pub left: Vec<Column>,
    pub right: Vec<Column>,
}

impl Columns {
    pub fn side(&self, side: Side) -> &[Column] {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    pub fn contains(&self, panel: Panel) -> bool {
        self.all().any(|c| c.panel == panel)
    }

    pub fn all(&self) -> impl Iterator<Item = &Column> {
        self.left.iter().chain(&self.right)
    }

    /// The widest `panel` can be while the terminals keep their room beside the other columns.
    pub fn widest(&self, panel: Panel, window: f32) -> f32 {
        let others: f32 = self
            .all()
            .filter(|c| c.panel != panel)
            .map(|c| c.width + c.panel.divider())
            .sum();
        window - TERMINAL_MIN - others - panel.divider()
    }
}

/// The columns to draw. `bar` is the Session bar's width, and `open` holds the open panels with
/// their widths, the one opened longest ago first.
///
/// While the terminals would get less than [`TERMINAL_MIN`], the panel opened longest ago on the
/// side of the newest one is left out (on the other side once that one has no other). It comes
/// back as soon as it fits. The newest is never left out: alone and still too wide, it is drawn
/// narrower, down to the least width of a sidebar.
pub fn arrange(
    sides: &PanelSides,
    bar: Option<f32>,
    open: &[(Panel, f32)],
    window: f32,
) -> Columns {
    let room = window - bar.unwrap_or(0.0) - TERMINAL_MIN;
    let taken = |list: &[(Panel, f32)]| -> f32 { list.iter().map(|(p, w)| w + p.divider()).sum() };
    let mut shown = open.to_vec();
    let mut left_out = Vec::new();
    while shown.len() > 1 && taken(&shown) > room {
        let newest = shown[shown.len() - 1].0.side(sides);
        let victim = shown[..shown.len() - 1]
            .iter()
            .position(|(p, _)| p.side(sides) == newest)
            .unwrap_or(0);
        left_out.push(shown.remove(victim));
    }
    for (panel, width) in left_out.into_iter().rev() {
        if taken(&shown) + width + panel.divider() <= room {
            shown.push((panel, width));
        }
    }
    if let [(panel, width)] = shown.as_mut_slice() {
        let fits = room - panel.divider();
        *width = width.min(fits.max(SIDEBAR_MIN_WIDTH));
    }
    if let Some(width) = bar {
        shown.push((Panel::Sessions, width));
    }
    let mut columns = Columns::default();
    for panel in OUTER_FIRST {
        let Some(&(_, width)) = shown.iter().find(|(p, _)| *p == panel) else {
            continue;
        };
        let column = Column { panel, width };
        match panel.side(sides) {
            Side::Left => columns.left.push(column),
            Side::Right => columns.right.push(column),
        }
    }
    columns
}

/// The width a pointer at `x` asks of a panel on `side` that begins `outer` from that edge of the
/// window.
pub fn dragged_width(side: Side, x: f32, window: f32, outer: f32) -> f32 {
    match side {
        Side::Left => x - outer,
        Side::Right => window - x - outer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANELS: [Panel; 4] = [Panel::Tickets, Panel::Diff, Panel::Todo, Panel::Ghosts];

    fn sides(bits: u8) -> PanelSides {
        let side = |bit: u8| {
            if bits & (1 << bit) == 0 {
                Side::Left
            } else {
                Side::Right
            }
        };
        PanelSides {
            sessions: side(0),
            tickets: side(1),
            diff: side(2),
            todo: side(3),
            ghosts: side(4),
            ..PanelSides::default()
        }
    }

    fn names(columns: &[Column]) -> Vec<Panel> {
        columns.iter().map(|c| c.panel).collect()
    }

    #[test]
    fn every_combination_of_sides_gives_each_open_panel_once_in_order() {
        let open = PANELS.map(|p| (p, 300.0));
        for bits in 0..32 {
            let sides = sides(bits);
            let columns = arrange(&sides, Some(68.0), &open, 10_000.0);
            for panel in OUTER_FIRST {
                let on: Vec<_> = columns.all().filter(|c| c.panel == panel).collect();
                assert_eq!(on.len(), 1, "{panel:?} with {bits}");
                assert!(names(columns.side(panel.side(&sides))).contains(&panel));
            }
            for side in [Side::Left, Side::Right] {
                let at: Vec<usize> = names(columns.side(side))
                    .iter()
                    .filter_map(|p| OUTER_FIRST.iter().position(|o| o == p))
                    .collect();
                assert!(at.is_sorted(), "{bits}: {at:?}");
            }
        }
    }

    #[test]
    fn the_default_sides_keep_the_window_as_it_was() {
        let open = [
            (Panel::Tickets, 300.0),
            (Panel::Diff, 360.0),
            (Panel::Todo, 320.0),
        ];
        let columns = arrange(&PanelSides::default(), Some(68.0), &open, 2000.0);
        assert_eq!(names(&columns.left), [Panel::Sessions, Panel::Tickets]);
        assert_eq!(names(&columns.right), [Panel::Diff, Panel::Todo]);
    }

    #[test]
    fn the_oldest_panel_on_the_newest_ones_side_makes_room_and_comes_back() {
        let sides = PanelSides::default();
        let open = [
            (Panel::Tickets, 300.0),
            (Panel::Diff, 300.0),
            (Panel::Todo, 320.0),
        ];
        let fits = TERMINAL_MIN + 304.0 + 304.0 + 320.0;
        assert!(arrange(&sides, None, &open, fits).contains(Panel::Diff));
        let narrow = arrange(&sides, None, &open, fits - 1.0);
        assert!(
            !narrow.contains(Panel::Diff),
            "not the older one on the left"
        );
        assert!(narrow.contains(Panel::Tickets) && narrow.contains(Panel::Todo));
        assert!(arrange(&sides, None, &open, fits).contains(Panel::Diff));
    }

    #[test]
    fn the_other_side_gives_way_when_the_newest_ones_side_has_no_other() {
        let open = [(Panel::Tickets, 300.0), (Panel::Diff, 360.0)];
        let columns = arrange(&PanelSides::default(), Some(68.0), &open, 1000.0);
        assert!(!columns.contains(Panel::Tickets));
        assert_eq!(
            columns.right,
            [Column {
                panel: Panel::Diff,
                width: 360.0
            }]
        );
    }

    #[test]
    fn a_panel_left_out_returns_when_a_smaller_one_still_fits() {
        let open = [
            (Panel::Diff, 200.0),
            (Panel::Todo, 600.0),
            (Panel::Tickets, 200.0),
        ];
        let columns = arrange(&sides(0b11100), None, &open, 900.0);
        assert!(columns.contains(Panel::Diff) && columns.contains(Panel::Tickets));
        assert!(!columns.contains(Panel::Todo));
    }

    #[test]
    fn a_lone_panel_narrows_and_is_never_left_out() {
        let open = [(Panel::Diff, 360.0)];
        let width = |window| arrange(&PanelSides::default(), None, &open, window).right[0].width;
        assert_eq!(width(TERMINAL_MIN + 364.0), 360.0);
        assert_eq!(width(TERMINAL_MIN + 304.0), 300.0);
        assert_eq!(width(480.0), SIDEBAR_MIN_WIDTH);
    }

    #[test]
    fn a_handle_drags_from_either_edge_up_to_the_terminals_room() {
        assert_eq!(dragged_width(Side::Left, 368.0, 2000.0, 68.0), 300.0);
        assert_eq!(dragged_width(Side::Right, 1700.0, 2000.0, 0.0), 300.0);
        assert_eq!(dragged_width(Side::Right, 1400.0, 2000.0, 320.0), 280.0);
        let open = [(Panel::Tickets, 300.0), (Panel::Diff, 300.0)];
        let columns = arrange(&PanelSides::default(), Some(68.0), &open, 1400.0);
        assert_eq!(
            columns.widest(Panel::Diff, 1400.0),
            1400.0 - 480.0 - 68.0 - 304.0 - 4.0
        );
    }

    #[test]
    fn the_saved_order_wins_and_unknown_names_are_dropped() {
        assert_eq!(opening_order(&[]), PANELS);
        let saved = ["diff", "soon", "tickets", "diff", "sessions"].map(String::from);
        assert_eq!(
            opening_order(&saved),
            [Panel::Todo, Panel::Ghosts, Panel::Diff, Panel::Tickets]
        );
    }
}
