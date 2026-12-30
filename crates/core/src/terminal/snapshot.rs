//! GPUI-free snapshot of what to draw: styled text segments and background
//! spans per row, produced under the terminal lock and painted afterwards.

use std::ops::Range;

use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{CursorShape, Rgb};

use super::colors::{self, Palette};
use super::model::TermModel;

#[derive(Debug, Clone, PartialEq)]
pub struct Seg {
    pub col: usize,
    pub cells: usize,
    pub text: String,
    pub fg: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub wide: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BgSpan {
    pub col: usize,
    pub cells: usize,
    pub color: Rgb,
}

#[derive(Debug, Default, Clone)]
pub struct RowSnap {
    /// Row index relative to the viewport top (-1 = the line peeking in
    /// above the viewport during a sub-line scroll).
    pub row: i32,
    pub segs: Vec<Seg>,
    pub bgs: Vec<BgSpan>,
    /// First selected column and how many cells from it.
    pub selected: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy)]
pub struct CursorSnap {
    pub col: usize,
    pub row: i32,
    pub shape: CursorShape,
}

#[derive(Debug, Default)]
pub struct Snapshot {
    pub rows: Vec<RowSnap>,
    pub cursor: Option<CursorSnap>,
    pub mode: TermMode,
    pub display_offset: usize,
    pub history: usize,
}

/// At `snap.segs.retain(|s| s.text.chars().any(|c| c != …`: Blank-only default-style segments need
/// no glyph painting.
pub fn snapshot(model: &TermModel, include_above: bool, pal: &Palette) -> Snapshot {
    let size = model.size();
    let grid = model.term().grid();
    let d = grid.display_offset() as i32;
    let history = model.history_size();
    let first = if include_above && (d as usize) < history {
        -1
    } else {
        0
    };
    let rows = row_snaps(model, first..size.lines as i32, d, pal);
    let mode = model.mode();
    let cursor = (d == 0 && mode.contains(TermMode::SHOW_CURSOR)).then(|| {
        let cur = grid.cursor.point;
        CursorSnap {
            col: cur.column.0,
            row: cur.line.0,
            shape: model.term().cursor_style().shape,
        }
    });
    Snapshot {
        rows,
        cursor,
        mode,
        display_offset: d as usize,
        history,
    }
}

/// The rows `live` of the live screen, wherever the view is scrolled to, numbered from 0 as the
/// first of them; the cursor is there when it stands on one.
pub fn snapshot_live(model: &TermModel, live: Range<usize>, pal: &Palette) -> Snapshot {
    let mut rows = row_snaps(model, live.start as i32..live.end as i32, 0, pal);
    for row in &mut rows {
        row.row -= live.start as i32;
    }
    let mode = model.mode();
    let cur = model.term().grid().cursor.point;
    let cursor = usize::try_from(cur.line.0)
        .ok()
        .filter(|l| mode.contains(TermMode::SHOW_CURSOR) && live.contains(l))
        .map(|l| CursorSnap {
            col: cur.column.0,
            row: (l - live.start) as i32,
            shape: model.term().cursor_style().shape,
        });
    Snapshot {
        rows,
        cursor,
        mode,
        display_offset: 0,
        history: model.history_size(),
    }
}

/// The viewport rows `range` of a view scrolled `d` lines up.
pub(super) fn row_snaps(
    model: &TermModel,
    range: Range<i32>,
    d: i32,
    pal: &Palette,
) -> Vec<RowSnap> {
    let size = model.size();
    let grid = model.term().grid();
    let selection = model
        .term()
        .selection
        .as_ref()
        .and_then(|s| s.to_range(model.term()));
    let mut rows = Vec::new();
    for row in range {
        let line = Line(row - d);
        let mut snap = RowSnap {
            row,
            ..Default::default()
        };
        let mut cur: Option<Seg> = None;
        if let Some(range) = &selection {
            let mut picked =
                (0..size.cols).filter(|c| range.contains(Point::new(line, Column(*c))));
            if let Some(from) = picked.next() {
                snap.selected = Some((from, 1 + picked.count()));
            }
        }
        for c in 0..size.cols {
            let cell = &grid[Point::new(line, Column(c))];
            let flags = cell.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let mut fg = colors::resolve(cell.fg, pal);
            let mut bg = colors::resolve(cell.bg, pal);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = Rgb {
                    r: fg.r / 3 * 2,
                    g: fg.g / 3 * 2,
                    b: fg.b / 3 * 2,
                };
            }
            let wide = flags.contains(Flags::WIDE_CHAR);
            let width = if wide { 2 } else { 1 };
            if bg != pal.bg {
                match snap.bgs.last_mut() {
                    Some(last) if last.color == bg && last.col + last.cells == c => {
                        last.cells += width
                    }
                    _ => snap.bgs.push(BgSpan {
                        col: c,
                        cells: width,
                        color: bg,
                    }),
                }
            }
            let ch = if flags.contains(Flags::HIDDEN) {
                ' '
            } else {
                cell.c
            };
            let bold = flags.intersects(Flags::BOLD);
            let italic = flags.contains(Flags::ITALIC);
            let underline = flags.intersects(Flags::ALL_UNDERLINES);
            let strike = flags.contains(Flags::STRIKEOUT);
            let joins = !wide
                && cur.as_ref().is_some_and(|s| {
                    !s.wide
                        && s.col + s.cells == c
                        && s.fg == fg
                        && s.bold == bold
                        && s.italic == italic
                        && s.underline == underline
                        && s.strike == strike
                });
            if let (true, Some(s)) = (joins, cur.as_mut()) {
                s.text.push(ch);
                s.cells += 1;
            } else {
                if let Some(s) = cur.take() {
                    snap.segs.push(s);
                }
                cur = Some(Seg {
                    col: c,
                    cells: width,
                    text: ch.to_string(),
                    fg,
                    bold,
                    italic,
                    underline,
                    strike,
                    wide,
                });
            }
            if let (Some(extra), Some(s)) = (cell.zerowidth(), cur.as_mut()) {
                s.text.extend(extra.iter());
            }
        }
        if let Some(s) = cur.take() {
            snap.segs.push(s);
        }
        snap.segs.retain(|s| s.text.chars().any(|c| c != ' '));
        rows.push(snap);
    }
    rows
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::terminal::GridSize;

    fn model() -> TermModel {
        TermModel::new(GridSize { cols: 20, lines: 5 }, 100)
    }

    #[test]
    fn styles_split_segments() {
        let mut m = model();
        m.feed(b"ab\x1b[1;31mCD\x1b[0m ef\x1b[3mG\x1b[0m");
        let s = snapshot(&m, false, &Palette::default());
        let segs = &s.rows[0].segs;
        assert_eq!(segs[0].text, "ab");
        assert_eq!(segs[1].text, "CD");
        assert!(segs[1].bold);
        assert_eq!(segs[1].fg, colors::indexed(1, &Palette::default()));
        assert!(segs.iter().any(|s| s.text == "G" && s.italic));
    }

    #[test]
    fn wide_chars_are_their_own_segment_two_cells() {
        let mut m = model();
        m.feed("a世b".as_bytes());
        let s = snapshot(&m, false, &Palette::default());
        let segs = &s.rows[0].segs;
        assert_eq!(segs.len(), 3);
        assert!(segs[1].wide && segs[1].cells == 2 && segs[1].col == 1);
        assert_eq!(segs[2].col, 3);
    }

    #[test]
    fn background_spans_and_extra_row() {
        let mut m = model();
        for i in 0..30 {
            m.feed(format!("l{i}\r\n").as_bytes());
        }
        m.feed(b"\x1b[41mxx\x1b[0m");
        m.scroll_lines(3);
        let s = snapshot(&m, true, &Palette::default());
        assert_eq!(s.rows[0].row, -1);
        assert!(s.cursor.is_none(), "cursor hidden while scrolled up");
        m.scroll_to_bottom();
        let s = snapshot(&m, false, &Palette::default());
        assert_eq!(s.rows[0].row, 0);
        assert!(s.rows.iter().any(|r| r.bgs.iter().any(|b| b.cells == 2)));
        assert!(s.cursor.is_some());
    }
}
