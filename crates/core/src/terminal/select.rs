//! Selecting text in a terminal, scrollback included, on alacritty's own selection (which
//! follows the text as output scrolls it).
//!
//! What is copied is what was selected: the text is taken at each step of the selection and
//! held. Once the cells under it hold something else, the highlight goes and the text stays
//! held until it is cleared or a new selection starts.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;

use super::TermModel;
use super::fold;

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
    /// Negative above the viewport, where a folded pane can show lines.
    pub row: i32,
    pub col: usize,
    pub right_half: bool,
}

impl TermModel {
    fn grid_point(&self, at: SelectAt) -> (Point, Side) {
        let size = self.size();
        let top = -(self.history_size() as i32);
        let line = at.row.saturating_sub(self.display_offset() as i32);
        let line = line.clamp(top, size.lines.saturating_sub(1) as i32);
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
        self.pick();
    }

    /// Moves the far end of the selection. False when there is none to move.
    pub fn extend_selection(&mut self, at: SelectAt) -> bool {
        let (point, side) = self.grid_point(at);
        let Some(selection) = self.term_mut().selection.as_mut() else {
            return false;
        };
        selection.update(point, side);
        self.pick();
        true
    }

    pub fn clear_selection(&mut self) {
        self.term_mut().selection = None;
        self.picked = None;
        self.shown = None;
    }

    /// Holds what is selected now, and what of it a folded view shows.
    fn pick(&mut self) {
        self.picked = self.under_selection();
        self.shown = self.picked.as_ref().and_then(|_| self.folded_text());
    }

    /// The text that was selected; `None` when nothing is. It can be held without a highlight.
    pub fn selection_text(&self) -> Option<String> {
        let picked = self.shown.as_ref().or(self.picked.as_ref());
        picked.filter(|s| !s.is_empty()).cloned()
    }

    /// Whether selected text is held although its highlight is gone.
    pub fn held(&self) -> bool {
        self.term().selection.is_none() && self.picked.as_ref().is_some_and(|s| !s.is_empty())
    }

    /// Ends the highlight when its cells no longer hold the text that was selected. Moving
    /// with the scrolled text is not a change.
    pub(super) fn drop_stale_selection(&mut self) {
        let shown = self.term().selection.is_some();
        if shown && self.picked.is_some() && self.under_selection() != self.picked {
            self.term_mut().selection = None;
        }
    }

    /// The selected text as a folded view shows it: a folded part's hidden lines are its
    /// "… +N lines" row. `None` when the selection covers none.
    fn folded_text(&self) -> Option<String> {
        if !self.folds() {
            return None;
        }
        let term = self.term();
        let selection = term.selection.as_ref()?;
        let range = selection.to_range(term)?;
        let mut from = range.start;
        let mut text = String::new();
        let mut cut = false;
        for hidden in fold::hidden(self) {
            if hidden.end <= from.line.0 || hidden.start > range.end.line.0 {
                continue;
            }
            cut = true;
            if hidden.start > from.line.0 {
                let end = Point::new(Line(hidden.start - 1), term.last_column());
                text.push_str(&term.bounds_to_string(from, end));
                if !text.ends_with('\n') {
                    text.push('\n');
                }
            }
            text.push_str(&format!("     … +{} lines", hidden.len()));
            if hidden.end > range.end.line.0 {
                return Some(text);
            }
            text.push('\n');
            from = Point::new(Line(hidden.end), Column(0));
        }
        if !cut {
            return None;
        }
        text.push_str(&term.bounds_to_string(from, range.end));
        if selection.ty == SelectionType::Lines {
            text.push('\n');
        }
        Some(text)
    }

    /// The text in the cells the selection covers now.
    ///
    /// At `let gap = end.column == term.last_column()`: A wide character that did not fit leaves a
    /// gap at the row's end and goes to the next row. For a range ending on the gap,
    /// `alacritty_terminal` adds a letter from the row above (or panics on the first one), so end
    /// on the character itself.
    fn under_selection(&self) -> Option<String> {
        let term = self.term();
        let selection = term.selection.as_ref()?;
        let range = selection.to_range(term)?;
        let mut end = range.end;
        let gap = end.column == term.last_column()
            && end.line < term.bottommost_line()
            && term.grid()[end]
                .flags
                .contains(Flags::LEADING_WIDE_CHAR_SPACER);
        if gap {
            end = Point::new(end.line + 1, Column(0));
        }
        let mut text = term.bounds_to_string(range.start, end);
        if selection.ty == SelectionType::Lines {
            text.push('\n');
        }
        Some(text)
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

    fn at(row: i32, col: usize, right_half: bool) -> SelectAt {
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

#[cfg(test)]
#[path = "select_tests.rs"]
mod exact_tests;
