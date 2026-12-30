//! The text under a terminal cell, with soft-wrapped rows joined, for finding paths in it.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;

use super::model::TermModel;

/// Rows joined above and below the pointed one.
const MAX_WRAPPED: i32 = 10;

/// Where one character of [`LineAt::text`] is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharCell {
    /// Relative to the viewport top; may lie outside the viewport.
    pub row: i32,
    pub col: usize,
    pub width: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineAt {
    pub text: String,
    /// The character of `text` in the pointed cell.
    pub index: usize,
    /// One per character of `text`.
    pub cells: Vec<CharCell>,
}

/// The logical line through the cell at viewport `row` and `col`.
///
/// At `out.text`: Tabs and empty cells separate words like spaces.
pub fn line_at(model: &TermModel, row: i32, col: usize) -> Option<LineAt> {
    let size = model.size();
    let grid = model.term().grid();
    let offset = model.display_offset() as i32;
    let at = Line(row - offset);
    let lines = -(grid.history_size() as i32)..size.lines as i32;
    if !lines.contains(&at.0) || col >= size.cols {
        return None;
    }
    let wraps = |line: Line| {
        grid[Point::new(line, Column(size.cols - 1))]
            .flags
            .contains(Flags::WRAPLINE)
    };
    let top = -(grid.history_size() as i32);
    let mut first = at;
    while first.0 > top && at.0 - first.0 < MAX_WRAPPED && wraps(first - 1) {
        first -= 1;
    }
    let mut last = at;
    while last.0 + 1 < size.lines as i32 && last.0 - at.0 < MAX_WRAPPED && wraps(last) {
        last += 1;
    }
    let mut out = LineAt {
        text: String::new(),
        index: 0,
        cells: Vec::new(),
    };
    for line in first.0..=last.0 {
        for c in 0..size.cols {
            let cell = &grid[Point::new(Line(line), Column(c))];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            if line == at.0 && c <= col {
                out.index = out.cells.len();
            }
            out.text
                .push(if cell.c.is_control() { ' ' } else { cell.c });
            out.cells.push(CharCell {
                row: line + offset,
                col: c,
                width,
            });
        }
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::GridSize;
    use super::*;
    use crate::pathref::candidates_at;

    fn model(cols: usize, text: &str) -> TermModel {
        let mut m = TermModel::new(GridSize { cols, lines: 5 }, 100);
        m.feed(text.as_bytes());
        m
    }

    #[test]
    fn a_wrapped_path_is_read_whole_from_either_row() {
        let m = model(10, "see src/deep/file.rs:3 x\r\nnext");
        for (row, col) in [(0, 6), (1, 4), (2, 1)] {
            let l = line_at(&m, row, col).unwrap();
            let r = &candidates_at(&l.text, l.index)[0];
            assert_eq!((r.path.as_str(), r.line), ("src/deep/file.rs", Some(3)));
            assert_eq!(
                l.cells[r.start],
                CharCell {
                    row: 0,
                    col: 4,
                    width: 1
                }
            );
        }
        assert!(line_at(&m, 3, 0).unwrap().text.starts_with("next"));
    }

    #[test]
    fn a_wide_character_takes_both_of_its_cells() {
        let m = model(20, "日 a.rs");
        assert_eq!(line_at(&m, 0, 1).unwrap().index, 0);
        let l = line_at(&m, 0, 3).unwrap();
        assert_eq!((l.index, l.cells[0].width), (2, 2));
        assert!(line_at(&m, 9, 0).is_none());
    }
}
