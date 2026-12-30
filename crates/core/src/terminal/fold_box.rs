//! The box of an opened part that is taller than the conversation area (ADR-0034): which of its
//! lines show, its height, and opening the part that holds a Find hit. Kept in memory with the
//! terminal, shared by its views and never saved.

use std::ops::Range;

use super::TermModel;
use super::fold::{self, FoldRow, Part};

/// The fewest rows of conversation area that hold a box.
const MIN_AREA: usize = 5;
/// The fewest rows of text a box can be dragged to.
const MIN_TEXT: usize = 3;
/// The rows "↑ N more" and "↓ N more".
const EDGES: usize = 2;

/// What is remembered of one part's box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Boxed {
    /// The first line of the part that shows; `None` follows the end.
    pub(super) top: Option<usize>,
    /// The rows of text the user dragged it to.
    pub(super) height: Option<usize>,
}

/// The lines of a part a box shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    pub(super) top: usize,
    pub(super) rows: usize,
}

/// The pane without the prompt area at the live bottom.
fn room(model: &TermModel) -> usize {
    let area = fold::area(model).map_or(0, |a| a.len());
    model.size().lines.saturating_sub(area)
}

/// How an opened `part` shows; `None` when it shows whole.
pub(super) fn view(model: &TermModel, part: &Part) -> Option<View> {
    let room = room(model);
    let len = part.lines.len();
    if room < MIN_AREA || len <= room {
        return None;
    }
    let state = model
        .boxes
        .get(&part.id(model))
        .copied()
        .unwrap_or_default();
    let rows = state
        .height
        .unwrap_or(room * 2 / 3)
        .clamp(MIN_TEXT, room - EDGES);
    let end = len - rows;
    let top = state.top.map_or(end, |top| top.min(end));
    Some(View { top, rows })
}

/// Whether `part` can still grow: nothing of the conversation was printed after it.
fn running(model: &TermModel, part: &Part) -> bool {
    let stop = fold::area(model).map_or_else(|| fold::screen(model), |a| a.start);
    !(part.lines.end..stop).any(|l| {
        let text = model.line_text(l);
        ["● ", "∴ ", "❯"].iter().any(|mark| text.starts_with(mark))
    })
}

/// A part that opens starts at the top of its text, a running one at its end. The dragged
/// height stays.
pub(super) fn opened(model: &mut TermModel, part: &Part) {
    let top = (!running(model, part)).then_some(0);
    model.boxes.entry(part.id(model)).or_default().top = top;
}

/// Shows the lines from `top` on, following the end once it is there.
fn set_top(model: &mut TermModel, part: &Part, top: usize, rows: usize) {
    let end = part.lines.len().saturating_sub(rows);
    let id = part.id(model);
    model.boxes.entry(id).or_default().top = (top < end).then_some(top);
}

/// The open part in a box on the pane row `at` of `shown`.
fn under(model: &TermModel, shown: &[Option<FoldRow>], at: usize) -> Option<(Part, View)> {
    let row = (*shown.get(at)?)?;
    let part = fold::part_at(model, row)?;
    if !model.open_parts().contains(&part.id(model)) {
        return None;
    }
    let view = view(model, &part)?;
    Some((part, view))
}

/// Whether the box on the pane row `at` can still move up, or down.
pub fn can_wheel(model: &TermModel, shown: &[Option<FoldRow>], at: usize, up: bool) -> bool {
    under(model, shown, at).is_some_and(|(part, view)| {
        if up {
            view.top > 0
        } else {
            view.top < part.lines.len() - view.rows
        }
    })
}

/// The wheel over the pane row `at`: `lines` up (negative: down) in the box there. False where
/// there is no box, or the box is at that end, and the wheel is the conversation's.
pub fn wheel(model: &mut TermModel, shown: &[Option<FoldRow>], at: usize, lines: i32) -> bool {
    let Some((part, view)) = under(model, shown, at) else {
        return false;
    };
    let by = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
    let end = part.lines.len() - view.rows;
    let top = if lines > 0 {
        view.top.saturating_sub(by)
    } else {
        view.top.saturating_add(by).min(end)
    };
    if top == view.top {
        return false;
    }
    set_top(model, &part, top, view.rows);
    true
}

/// A drag of a box's lower edge in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeDrag {
    head: i32,
    id: i64,
    rows: usize,
}

/// The drag that a press on the pane row `at` starts, when that row is a box's lower edge.
pub fn edge_at(model: &TermModel, shown: &[Option<FoldRow>], at: usize) -> Option<EdgeDrag> {
    let Some(FoldRow::Edge { up: false, .. }) = *shown.get(at)? else {
        return None;
    };
    let (part, view) = under(model, shown, at)?;
    Some(EdgeDrag {
        head: part.lines.start,
        id: part.id(model),
        rows: view.rows,
    })
}

/// Moves the dragged edge `by` rows down from where it was pressed. `shown` is the last
/// layout; scrolled up, the upper edge stays on its row, at the live bottom the view stays there
/// and follows the output.
pub fn drag_edge(model: &mut TermModel, shown: &[Option<FoldRow>], drag: EdgeDrag, by: i32) {
    let room = room(model);
    if room < MIN_AREA {
        return;
    }
    let by = isize::try_from(by).unwrap_or(0);
    let rows = drag
        .rows
        .saturating_add_signed(by)
        .clamp(MIN_TEXT, room - EDGES);
    let upper = shown.iter().position(
        |r| matches!(r, Some(FoldRow::Edge { head, up: true, .. }) if *head == drag.head),
    );
    model.boxes.entry(drag.id).or_default().height = Some(rows);
    if model.display_offset() > 0
        && let Some(at) = upper
    {
        fold::keep_row(
            model,
            at,
            |r| matches!(r, FoldRow::Edge { head, up: true, .. } if head == drag.head),
        );
    }
}

/// Shows the Find hit on `line`: opens the folded part that hides it, moves its box to it, and
/// scrolls it into the pane, clear of the first `covered` rows when it ends right of the middle
/// (`right`) and of the `pinned` live rows. True when anything moved.
pub fn reveal(
    model: &mut TermModel,
    line: i32,
    right: bool,
    covered: usize,
    pinned: Option<Range<usize>>,
) -> bool {
    let mut moved = false;
    if let Some(part) = fold::parts(model)
        .into_iter()
        .find(|p| p.lines.contains(&line))
    {
        let within = usize::try_from(line - part.lines.start).unwrap_or(0);
        if within >= part.keep && !model.open_parts().contains(&part.id(model)) {
            fold::flip(model, part.id(model));
            opened(model, &part);
            moved = true;
        }
        if model.open_parts().contains(&part.id(model))
            && let Some(view) = view(model, &part)
            && !(view.top..view.top + view.rows).contains(&within)
        {
            set_top(
                model,
                &part,
                within.saturating_sub(view.rows / 2),
                view.rows,
            );
            moved = true;
        }
    }
    let rows = fold::layout(model);
    let pane = model.size().lines;
    // Scrolled up, the pinned prompt lies over the bottom rows.
    let boxed = pinned.map_or(0, |p| p.len());
    let end = pane - if model.display_offset() > 0 { boxed } else { 0 };
    let shown = rows.iter().position(|r| *r == Some(FoldRow::Line(line)));
    if shown.is_some_and(|at| at < end && !(at < covered && right)) {
        return moved;
    }
    let before = model.display_offset();
    let middle = pane.saturating_sub(boxed) / 2;
    fold::keep_row(model, middle, |r| r == FoldRow::Line(line));
    moved || model.display_offset() != before
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::terminal::GridSize;
    use crate::terminal::find::Finder;
    use crate::terminal::select::{SelectAt, SelectBy};

    fn filled(output: usize, after: &str, rows: usize) -> TermModel {
        let mut text = String::from("● Bash(seq)");
        for i in 0..output {
            let mark = if i == 0 { "  ⎿  " } else { "     " };
            text.push_str(&format!("\r\n{mark}n{i}"));
        }
        text.push_str(after);
        let size = GridSize {
            cols: 40,
            lines: rows,
        };
        let mut m = TermModel::new(size, 5000);
        m.set_full_output(true);
        m.feed(text.as_bytes());
        m
    }

    fn shown(m: &TermModel) -> Vec<String> {
        fold::layout(m)
            .into_iter()
            .map(|r| match r {
                Some(FoldRow::Line(l)) => m.line_text(l).trim().to_owned(),
                Some(FoldRow::More { hidden, .. }) => format!("+{hidden}"),
                Some(FoldRow::Edge { up, more, .. }) => {
                    format!("{}{more}", if up { "^" } else { "v" })
                }
                None => String::new(),
            })
            .collect()
    }

    fn click(m: &mut TermModel, row: impl Fn(&str) -> bool) {
        let at = shown(m).iter().position(|t| row(t)).expect("a row");
        fold::toggle(m, &fold::layout(m), at).expect("a part");
    }

    fn edges(m: &TermModel) -> (usize, usize) {
        let pane = shown(m);
        let up = pane.iter().position(|t| t.starts_with('^')).expect("up");
        let down = pane.iter().position(|t| t.starts_with('v')).expect("down");
        (up, down)
    }

    fn text_rows(m: &TermModel) -> usize {
        let (up, down) = edges(m);
        down - up - 1
    }

    /// Text rows of the first part's box, also with an edge outside the pane.
    fn height(m: &TermModel) -> usize {
        view(m, &fold::parts(m)[0]).expect("a box").rows
    }

    fn opened_long() -> TermModel {
        let mut m = filled(1000, "\r\n● done", 30);
        click(&mut m, |t| t.starts_with('+'));
        m
    }

    #[test]
    fn a_long_part_opens_in_a_box_that_the_wheel_and_its_edge_move() {
        let mut m = opened_long();
        assert_eq!(text_rows(&m), 20, "{:?}", shown(&m));
        let (up, down) = edges(&m);
        assert_eq!(shown(&m)[up], "^0");
        assert_eq!(shown(&m)[down], "v980");
        let offset = m.display_offset();
        let rows = fold::layout(&m);
        assert!(
            !wheel(&mut m, &rows, up, 3),
            "at the top: the conversation's"
        );
        assert!(wheel(&mut m, &rows, up + 1, -5));
        assert_eq!(shown(&m)[up], "^5");
        assert_eq!(m.display_offset(), offset);
        assert!(wheel(&mut m, &rows, up + 1, -5000));
        assert_eq!(shown(&m)[down], "v0");
        assert!(!wheel(&mut m, &rows, up + 1, -1));

        let drag = edge_at(&m, &fold::layout(&m), down).expect("the lower edge");
        for (by, rows) in [(100, 28), (-100, 3), (0, 20)] {
            let shown = fold::layout(&m);
            drag_edge(&mut m, &shown, drag, by);
            assert_eq!(height(&m), rows, "dragged by {by}");
        }
    }

    #[test]
    fn a_smaller_pane_shrinks_the_box_and_folding_keeps_its_height() {
        let mut m = opened_long();
        let rows = fold::layout(&m);
        let down = edges(&m).1;
        let drag = edge_at(&m, &rows, down).expect("the lower edge");
        drag_edge(&mut m, &rows, drag, 4);
        assert_eq!(text_rows(&m), 24);
        let boxed = |m: &TermModel| view(m, &fold::parts(m)[0]).map(|v| v.rows);
        for (lines, rows) in [(12, Some(10)), (4, None), (30, Some(24))] {
            m.resize(GridSize { cols: 40, lines });
            assert_eq!(boxed(&m), rows, "{lines} rows");
        }
        m.scroll_to_bottom();
        click(&mut m, |t| t.starts_with('^') || t.starts_with('v'));
        click(&mut m, |t| t.starts_with('+'));
        assert_eq!(text_rows(&m), 24);
    }

    #[test]
    fn growing_a_box_keeps_the_live_bottom_and_scrolled_up_keeps_its_upper_edge() {
        let mut m = opened_long();
        assert_eq!(m.display_offset(), 0);
        let rows = fold::layout(&m);
        let drag = edge_at(&m, &rows, edges(&m).1).expect("the lower edge");
        drag_edge(&mut m, &rows, drag, 100);
        assert_eq!(height(&m), 28);
        assert_eq!(m.display_offset(), 0);
        m.feed(b"\r\nafter");
        assert_eq!(m.display_offset(), 0);
        assert!(shown(&m).contains(&"after".to_owned()), "{:?}", shown(&m));

        let mut m = opened_long();
        for _ in 0..40 {
            m.feed(b"\r\nafter");
        }
        m.scroll_rows(1000);
        let upper = edges(&m).0;
        let rows = fold::layout(&m);
        let lower = edges(&m).1;
        let drag = edge_at(&m, &rows, lower).expect("the lower edge");
        drag_edge(&mut m, &rows, drag, 5);
        assert!(m.display_offset() > 0);
        assert_eq!(edges(&m).0, upper);
        assert_eq!(text_rows(&m), 25);
    }

    #[test]
    fn a_running_box_follows_its_end_until_the_wheel_leaves_it() {
        let line = |i: usize| format!("\r\x1b[K     m{i}\r\n✻ Working");
        let mut running = filled(30, "\r\n✻ Working", 12);
        click(&mut running, |t| t.starts_with('+'));
        assert_eq!(text_rows(&running), 8, "{:?}", shown(&running));
        assert_eq!(shown(&running)[edges(&running).1], "v0");
        // A line added inside the part, over the spinner.
        running.feed(line(1).as_bytes());
        assert!(shown(&running).contains(&"m1".to_owned()));
        let rows = fold::layout(&running);
        let at = edges(&running).0 + 1;
        assert!(wheel(&mut running, &rows, at, 2));
        running.feed(line(2).as_bytes());
        assert!(!shown(&running).contains(&"m2".to_owned()));
        assert_eq!(
            running.display_offset(),
            0,
            "the conversation still follows"
        );
    }

    fn drag_select(m: &mut TermModel, from: usize, to: usize) -> String {
        let rows = fold::layout(m);
        let offset = i32::try_from(m.display_offset()).expect("small");
        let at = |row: usize, col, right_half| {
            let Some(FoldRow::Line(l)) = rows[row] else {
                panic!("a text row");
            };
            SelectAt {
                row: l + offset,
                col,
                right_half,
            }
        };
        m.start_selection(at(from, 0, false), SelectBy::Character);
        m.extend_selection(at(to, 39, true));
        m.selection_text().expect("text")
    }

    #[test]
    fn a_copy_shows_a_folded_part_and_has_all_of_a_box() {
        let mut m = filled(6, "\r\n● done", 30);
        let done = shown(&m).iter().position(|t| t == "● done").expect("row");
        let text = drag_select(&mut m, 0, done);
        assert_eq!(
            text,
            "● Bash(seq)\n  ⎿  n0\n     n1\n     n2\n     … +3 lines\n● done"
        );

        let mut m = opened_long();
        m.scroll_rows(10_000);
        let (up, down) = edges(&m);
        let text = drag_select(&mut m, up - 1, down + 1);
        assert_eq!(text.lines().count(), 1002, "header, 1000 lines, answer");
        assert!(text.contains("     n500\n"));
    }

    #[test]
    fn the_current_find_hit_opens_its_part_and_is_in_view() {
        let mut m = filled(1000, "\r\n● done", 30);
        let mut finder = Finder::new("n500");
        finder.search(&mut m);
        assert_eq!(finder.counts().total, 1);
        let (line, right) = finder.current_at(&m).expect("a hit");
        assert!(reveal(&mut m, line, right, 1, None));
        assert!(shown(&m).contains(&"n500".to_owned()), "{:?}", shown(&m));
        assert_eq!(text_rows(&m), 20);
        assert!(!reveal(&mut m, line, right, 1, None), "already in view");
    }
}
