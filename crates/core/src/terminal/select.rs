//! Selecting text in a terminal, scrollback included, on alacritty's own selection (which
//! follows the text as output scrolls it).

use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};

use super::TermModel;

/// What a click selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectBy {
    Character,
    Word,
    Line,
}

impl SelectBy {
    /// Single, double and triple click.
    pub fn clicks(count: usize) -> Self {
        match count {
            0 | 1 => Self::Character,
            2 => Self::Word,
            _ => Self::Line,
        }
    }
}

/// A place in the viewport: cell, and which half of it the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectAt {
    pub row: usize,
    pub col: usize,
    pub right_half: bool,
}

impl TermModel {
    fn grid_point(&self, at: SelectAt) -> (Point, Side) {
        let size = self.size();
        let line = at.row.min(size.lines.saturating_sub(1)) as i32 - self.display_offset() as i32;
        let column = at.col.min(size.cols.saturating_sub(1));
        let side = if at.right_half {
            Side::Right
        } else {
            Side::Left
        };
        (Point::new(Line(line), Column(column)), side)
    }

    /// Starts a new selection. A single cell by character is empty until it is extended.
    pub fn start_selection(&mut self, at: SelectAt, by: SelectBy) {
        let kind = match by {
            SelectBy::Character => SelectionType::Simple,
            SelectBy::Word => SelectionType::Semantic,
            SelectBy::Line => SelectionType::Lines,
        };
        let (point, side) = self.grid_point(at);
        self.term_mut().selection = Some(Selection::new(kind, point, side));
    }

    /// Moves the far end of the selection. False when there is none to move.
    pub fn extend_selection(&mut self, at: SelectAt) -> bool {
        let (point, side) = self.grid_point(at);
        match self.term_mut().selection.as_mut() {
            Some(selection) => {
                selection.update(point, side);
                true
            }
            None => false,
        }
    }

    pub fn clear_selection(&mut self) {
        self.term_mut().selection = None;
    }

    /// The selected text; `None` when nothing is selected.
    pub fn selection_text(&self) -> Option<String> {
        self.term().selection_to_string().filter(|s| !s.is_empty())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::terminal::GridSize;
    use crate::terminal::colors::Palette;
    use crate::terminal::snapshot::snapshot;

    fn model() -> TermModel {
        let mut m = TermModel::new(GridSize { cols: 20, lines: 3 }, 100);
        m.feed(b"one two\r\nthree four\r\nfive\r\nsix\r\nseven");
        m
    }

    fn at(row: usize, col: usize, right_half: bool) -> SelectAt {
        SelectAt {
            row,
            col,
            right_half,
        }
    }

    #[test]
    fn drag_word_and_line() {
        let mut m = model();
        m.start_selection(at(0, 0, false), SelectBy::Character);
        assert_eq!(m.selection_text(), None, "a click alone selects nothing");
        m.extend_selection(at(0, 2, true));
        assert_eq!(m.selection_text().as_deref(), Some("fiv"));
        m.start_selection(at(2, 1, false), SelectBy::clicks(2));
        assert_eq!(m.selection_text().as_deref(), Some("seven"));
        m.start_selection(at(1, 1, false), SelectBy::clicks(3));
        assert_eq!(m.selection_text().as_deref(), Some("six\n"));
        m.clear_selection();
        assert_eq!(m.selection_text(), None);
        assert!(!m.extend_selection(at(0, 0, false)));
    }

    #[test]
    fn a_selection_reaches_across_scrollback_and_follows_output() {
        let mut m = model();
        m.scroll_lines(2);
        m.start_selection(at(0, 0, false), SelectBy::Character);
        m.scroll_to_bottom();
        m.extend_selection(at(0, 3, true));
        let text = "one two\nthree four\nfive";
        assert!(
            m.selection_text()
                .unwrap()
                .starts_with("one two\nthree four\n")
        );
        let before = m.selection_text();
        m.feed(b"\r\nmore\r\nand more");
        assert_eq!(m.selection_text(), before, "{text}");
    }

    #[test]
    fn selected_cells_are_in_the_snapshot() {
        let mut m = model();
        m.start_selection(at(0, 1, false), SelectBy::Character);
        m.extend_selection(at(1, 0, true));
        let s = snapshot(&m, false, &Palette::default());
        assert_eq!(s.rows[0].selected, Some((1, 19)));
        assert_eq!(s.rows[1].selected, Some((0, 1)));
        assert_eq!(s.rows[2].selected, None);
    }
}
