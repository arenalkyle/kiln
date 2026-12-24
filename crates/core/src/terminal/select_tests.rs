//! Copy gives the exact letters that were selected.

use super::{SelectAt, SelectBy};
use crate::terminal::{GridSize, TermModel};

const COLS: usize = 10;

fn model(cols: usize, fed: &str) -> TermModel {
    let mut m = TermModel::new(GridSize { cols, lines: 4 }, 100);
    m.feed(fed.as_bytes());
    m
}

fn at(row: usize, col: usize, right_half: bool) -> SelectAt {
    SelectAt {
        row,
        col,
        right_half,
    }
}

/// Drags from the left half of `from` to the right half of `to` (row, column).
fn drag(m: &mut TermModel, from: (usize, usize), to: (usize, usize)) -> Option<String> {
    m.start_selection(at(from.0, from.1, false), SelectBy::Character);
    m.extend_selection(at(to.0, to.1, true));
    m.selection_text()
}

#[test]
fn an_overwrite_takes_the_highlight_and_keeps_the_text() {
    let mut m = model(COLS, "old text");
    assert_eq!(drag(&mut m, (0, 0), (0, 2)).as_deref(), Some("old"));
    m.feed(b"\rnew");
    assert_eq!(
        m.selection_text().as_deref(),
        Some("old"),
        "never something else"
    );
    assert!(m.term().selection.is_none(), "the highlight goes");
    assert!(m.held());
    m.feed(b"\x1b[2J");
    assert!(!m.extend_selection(at(0, 1, true)), "nothing left to drag");
    assert_eq!(m.selection_text().as_deref(), Some("old"));
    m.clear_selection();
    assert!(!m.held());
    assert_eq!(m.selection_text(), None);
}

#[test]
fn a_new_click_lets_the_held_text_go() {
    let mut m = model(COLS, "old text");
    drag(&mut m, (0, 0), (0, 2));
    assert!(!m.held(), "the highlight still shows it");
    m.feed(b"\x1b[2J");
    assert!(m.held());
    m.start_selection(at(0, 0, false), SelectBy::Character);
    assert!(!m.held());
    assert_eq!(m.selection_text(), None);
}

#[test]
fn an_overwrite_elsewhere_keeps_the_selection() {
    let mut m = model(COLS, "old text");
    drag(&mut m, (0, 0), (0, 2));
    m.feed(b"\x1b[1;5HTEXT\r\nbelow");
    assert_eq!(m.selection_text().as_deref(), Some("old"));
}

#[test]
fn a_later_drag_step_takes_the_text_again() {
    let mut m = model(COLS, "abcdef");
    drag(&mut m, (0, 0), (0, 1));
    m.extend_selection(at(0, 3, true));
    assert_eq!(m.selection_text().as_deref(), Some("abcd"));
}

/// At `m.scroll_to_bottom();`: A scroll region moving under the program's hand is a move as well.
#[test]
fn scrolling_is_not_a_change() {
    let mut m = model(COLS, "one\r\ntwo\r\nthree");
    assert_eq!(drag(&mut m, (0, 0), (0, 2)).as_deref(), Some("one"));
    m.feed(b"\r\nfour\r\nfive\r\nsix");
    assert_eq!(m.selection_text().as_deref(), Some("one"));
    m.scroll_lines(2);
    assert_eq!(m.selection_text().as_deref(), Some("one"));
    m.scroll_to_bottom();
    assert_eq!(drag(&mut m, (2, 0), (2, 3)).as_deref(), Some("five"));
    m.feed(b"\x1b[1;4r\x1b[S\x1b[r");
    assert_eq!(m.selection_text().as_deref(), Some("five"));
}

/// At `type Row =`: (what, fed, from, to, copied)
#[test]
fn every_row_of_the_table_copies_exactly() {
    type Row = (
        &'static str,
        &'static str,
        (usize, usize),
        (usize, usize),
        &'static str,
    );
    let rows: &[Row] = &[
        ("accent as one", "caf\u{e9}!", (0, 0), (0, 3), "caf\u{e9}"),
        (
            "accent as two",
            "cafe\u{301}!",
            (0, 0),
            (0, 3),
            "cafe\u{301}",
        ),
        ("CJK", "漢字かな", (0, 0), (0, 7), "漢字かな"),
        (
            "joiners",
            "👨\u{200d}👩\u{200d}👧!",
            (0, 0),
            (0, 6),
            "👨\u{200d}👩\u{200d}👧!",
        ),
        ("skin tone", "👍\u{1f3fd}!", (0, 0), (0, 4), "👍\u{1f3fd}!"),
        (
            "wide at the end",
            "abcdefgh漢\r\nx",
            (0, 0),
            (1, 0),
            "abcdefgh漢\nx",
        ),
        (
            "wide pushed to the next line",
            "abcdefghi漢",
            (0, 0),
            (1, 1),
            "abcdefghi漢",
        ),
        (
            "up to the gap a wide one left",
            "abcdefghi漢",
            (0, 0),
            (0, 9),
            "abcdefghi漢",
        ),
        (
            "before the gap a wide one left",
            "abcdefghi漢",
            (0, 0),
            (0, 1),
            "ab",
        ),
        (
            "the same below another line",
            "top\r\nabcdefghi漢",
            (1, 0),
            (1, 1),
            "ab",
        ),
        (
            "box drawing",
            "┌──┐\r\n│ab│\r\n└──┘",
            (0, 0),
            (2, 3),
            "┌──┐\n│ab│\n└──┘",
        ),
        ("tab", "a\tb", (0, 0), (0, 8), "a\tb"),
        (
            "tab over text",
            "abc\r\x1b[C\t.",
            (0, 0),
            (0, 8),
            "abc     .",
        ),
        ("wrapped", "abcdefghijklm", (0, 0), (1, 2), "abcdefghijklm"),
        (
            "wrapped at a space",
            "abcdefghi jk",
            (0, 0),
            (1, 1),
            "abcdefghi jk",
        ),
        ("line break", "ab\r\ncd", (0, 0), (1, 1), "ab\ncd"),
        ("empty line", "ab\r\n\r\ncd", (0, 0), (2, 1), "ab\n\ncd"),
        ("trailing spaces", "ab   \r\ncd", (0, 0), (1, 1), "ab\ncd"),
        ("spaces before text", "ab   c", (0, 0), (0, 3), "ab  "),
        ("indent", "    x", (0, 0), (0, 4), "    x"),
    ];
    let mut wrong = Vec::new();
    for &(what, fed, from, to, copied) in rows {
        let got = drag(&mut model(COLS, fed), from, to);
        if got.as_deref() != Some(copied) {
            wrong.push(format!("{what}: {got:?}, not {copied:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// At `assert_eq!(copied((1, false), (3, …`: Begins on it: whole from any half but the very last
/// one.
///
/// At `assert_eq!(copied((0, false), (1, …`: Ends on it: whole from any half but the very first
/// one.
#[test]
fn half_of_a_wide_character() {
    let mut m = model(COLS, "a漢b");
    let mut copied = |from: (usize, bool), to: (usize, bool)| {
        m.start_selection(at(0, from.0, from.1), SelectBy::Character);
        m.extend_selection(at(0, to.0, to.1));
        m.selection_text()
    };
    assert_eq!(copied((1, false), (3, true)).as_deref(), Some("漢b"));
    assert_eq!(copied((1, true), (3, true)).as_deref(), Some("漢b"));
    assert_eq!(copied((2, false), (3, true)).as_deref(), Some("漢b"));
    assert_eq!(copied((2, true), (3, true)).as_deref(), Some("b"));
    assert_eq!(copied((0, false), (1, false)).as_deref(), Some("a"));
    assert_eq!(copied((0, false), (1, true)).as_deref(), Some("a漢"));
    assert_eq!(copied((0, false), (2, false)).as_deref(), Some("a漢"));
    assert_eq!(copied((0, false), (2, true)).as_deref(), Some("a漢"));
}

#[test]
fn words_and_lines() {
    let mut m = model(COLS, "top\r\nabcdefghi漢 z");
    m.start_selection(at(1, 0, false), SelectBy::Line);
    assert_eq!(m.selection_text().as_deref(), Some("abcdefghi漢 z\n"));
    m.start_selection(at(2, 0, false), SelectBy::Word);
    assert_eq!(m.selection_text().as_deref(), Some("abcdefghi漢"));
}

#[test]
fn across_scrollback() {
    let mut m = model(COLS, "one\r\ntwo\r\nabcdefghijkl\r\nfour\r\nfive\r\nsix");
    m.scroll_lines(3);
    m.start_selection(at(0, 0, false), SelectBy::Character);
    m.scroll_to_bottom();
    m.extend_selection(at(3, 2, true));
    assert_eq!(
        m.selection_text().as_deref(),
        Some("one\ntwo\nabcdefghijkl\nfour\nfive\nsix")
    );
}

/// At `m.resize(GridSize { cols: 20, lines: 2 });`: Fewer or more rows only move the text.
#[test]
fn after_a_resize() {
    let mut m = model(COLS, "abcdefghijklm\r\nnext");
    drag(&mut m, (0, 0), (0, 2));
    m.resize(GridSize { cols: 6, lines: 4 });
    assert_eq!(m.selection_text().as_deref(), Some("abc"));
    assert!(m.held(), "the lines were wrapped anew");
    m.scroll_lines(100);
    assert_eq!(
        drag(&mut m, (0, 0), (3, 3)).as_deref(),
        Some("abcdefghijklm\nnext")
    );
    m.resize(GridSize { cols: 20, lines: 4 });
    m.scroll_lines(100);
    assert_eq!(
        drag(&mut m, (0, 0), (1, 3)).as_deref(),
        Some("abcdefghijklm\nnext")
    );
    m.resize(GridSize { cols: 20, lines: 2 });
    assert_eq!(m.selection_text().as_deref(), Some("abcdefghijklm\nnext"));
    m.resize(GridSize { cols: 20, lines: 4 });
    assert_eq!(m.selection_text().as_deref(), Some("abcdefghijklm\nnext"));
}
