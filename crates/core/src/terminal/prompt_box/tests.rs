#![allow(clippy::unwrap_used)]

use super::super::GridSize;
use super::super::colors::Palette;
use super::super::find::Mark;
use super::super::row_map::RowMap;
use super::super::snapshot::snapshot;
use super::*;

/// Screens recorded from Claude Code 2.1.358, with paths, plan and lists made neutral. The first
/// line is `cols rows cursor_row cursor_col shown|hidden`, then `row|text`. The text
/// has no attributes; `new_session` adds the inverse cell that Claude draws as its cursor.
fn screen(recording: &str) -> TermModel {
    let mut lines = recording.lines();
    let head: Vec<&str> = lines.next().unwrap().split(' ').collect();
    let number = |i: usize| head[i].parse::<usize>().unwrap();
    let size = GridSize {
        cols: number(0),
        lines: number(1),
    };
    let mut model = TermModel::new(size, 100);
    for line in lines {
        let (row, text) = line.split_once('|').unwrap();
        let row = row.parse::<usize>().unwrap() + 1;
        model.feed(format!("\x1b[{row};1H{text}").as_bytes());
    }
    let shown = if head[4] == "shown" { 'h' } else { 'l' };
    model.feed(format!("\x1b[{};{}H\x1b[?25{shown}", number(2) + 1, number(3) + 1).as_bytes());
    model
}

macro_rules! recorded {
    ($name:literal) => {
        screen(include_str!(concat!("fixtures/", $name, ".txt")))
    };
}

fn found(model: &TermModel) -> Option<(i32, i32)> {
    prompt_box(model).map(|r| (r.start.0, r.end.0))
}

#[test]
fn the_box_is_found_on_every_recorded_prompt() {
    let cases = [
        ("empty", recorded!("empty"), (14, 19)),
        ("one", recorded!("one"), (14, 19)),
        ("several", recorded!("several"), (14, 21)),
        ("several, cursor on top", recorded!("several_top"), (14, 21)),
        ("narrow, wrapped", recorded!("narrow_wrap"), (6, 13)),
        ("commands", recorded!("slash"), (11, 29)),
        ("narrow commands", recorded!("narrow_slash"), (6, 24)),
        ("shell mode", recorded!("bang"), (13, 18)),
        ("pasted text", recorded!("pasted"), (13, 18)),
        ("files menu", recorded!("at_menu"), (11, 27)),
        ("help", recorded!("help"), (14, 24)),
        ("full screen", recorded!("full_two"), (24, 30)),
        ("after streaming", recorded!("stream_live"), (14, 19)),
        ("after a question", recorded!("after_question"), (21, 26)),
    ];
    for (name, model, expected) in cases {
        assert_eq!(found(&model), Some(expected), "{name}");
        assert!(!asks(&model), "{name}");
    }
}

#[test]
fn a_dialog_has_no_box_and_asks() {
    for (name, model) in [
        ("trust", recorded!("trust")),
        ("model menu", recorded!("model_menu")),
        ("permission", recorded!("permission")),
        ("narrow permission", recorded!("narrow_permission")),
        ("question", recorded!("question")),
    ] {
        assert_eq!(found(&model), None, "{name}");
        assert!(asks(&model), "{name}");
    }
}

#[test]
fn a_screen_without_the_box_is_not_guessed() {
    let mut shell = TermModel::new(GridSize { cols: 20, lines: 6 }, 100);
    shell.feed(b"$ ls\r\nfile\r\n$ ");
    assert_eq!(found(&shell), None);
    let rule = "─".repeat(20);
    shell.feed(format!("\x1b[2J\x1b[H{rule}\r\noutput\r\n{rule}\x1b[2;3H").as_bytes());
    assert_eq!(found(&shell), None, "no prompt mark between the rules");
}

#[test]
fn a_new_sessions_prompt_area_reaches_the_bottom_edge() {
    let m = recorded!("empty");
    let area = prompt_area(&m).unwrap();
    assert_eq!(area, 14..19);
    let gap = m.size().lines - area.end;
    assert!(m.line_text(18).contains("manual mode on"));
    assert_eq!(
        18 + gap,
        m.size().lines - 1,
        "the mode line is on the last row"
    );
    assert!(
        !m.line_text(1).is_empty(),
        "the conversation stays at the top"
    );
    assert!(
        m.line_text(14).starts_with(RULE),
        "the gap ends above the box"
    );
}

#[test]
fn a_new_session_with_claudes_own_cursor_has_its_area_on_the_bottom_edge() {
    let m = recorded!("new_session");
    assert!(!m.mode().contains(TermMode::SHOW_CURSOR));
    assert_eq!(found(&m), Some((10, 17)));
    assert!(!asks(&m));
    assert!(prompt_is_empty(&m));
    assert_eq!(prompt_area(&m), Some(10..17));
    let map = RowMap::claude(&m);
    assert!(m.line_text(16).contains("auto mode on"));
    assert_eq!(map.row(16), 29, "the mode line is on the last row");
    assert!(m.line_text(0).contains("Claude Code v2.1.358"));
    assert_eq!(map.row(0), 0, "the conversation stays at the top");
    assert_eq!(map.row(9), 9);
    for row in 10..23 {
        assert_eq!(map.line(row), None, "row {row}");
    }
    assert_eq!(map.line(23), Some(10));
}

#[test]
fn a_hidden_cursor_needs_an_inverse_cell_inside_the_box() {
    let rule = "─".repeat(20);
    let block = "\x1b[7m \x1b[27m";
    for (name, above, typed, under, cursor, expected) in [
        ("inside", "", block, "", "l", Some((1, 5))),
        ("none", "", "", "", "l", None),
        ("only above", block, "", "", "l", None),
        ("only under", "", "", block, "l", None),
        ("visible", "", "", "", "h", Some((1, 5))),
    ] {
        let mut m = TermModel::new(GridSize { cols: 20, lines: 8 }, 100);
        m.feed(
            format!("{above}\r\n{rule}\r\n❯ {typed}\r\n{rule}\r\n  footer{under}\x1b[3;3H\x1b[?25{cursor}")
                .as_bytes(),
        );
        assert_eq!(found(&m), expected, "{name}");
    }
}

#[test]
fn a_dialogs_prompt_area_starts_at_its_rule() {
    for (name, model, expected) in [
        ("permission", recorded!("permission"), 14..29),
        ("narrow permission", recorded!("narrow_permission"), 12..29),
        ("question", recorded!("question"), 18..29),
        ("trust", recorded!("trust"), 1..12),
        ("model menu", recorded!("model_menu"), 13..27),
    ] {
        assert_eq!(prompt_area(&model), Some(expected), "{name}");
    }
    let m = recorded!("permission");
    let gap = m.size().lines - prompt_area(&m).unwrap().end;
    assert!(m.line_text(28).contains("sc to cancel"));
    assert_eq!(28 + gap, m.size().lines - 1, "it ends on the last row");
}

/// The `/config` and `/status` screens are written here, not recorded.
#[test]
fn a_screen_without_a_found_start_has_no_prompt_area() {
    let size = GridSize { cols: 20, lines: 8 };
    let rule = "─".repeat(20);
    for (name, feed) in [
        ("shell", "$ ls\r\nfile\r\n$ ".to_owned()),
        (
            "config",
            format!("{rule}\r\n  Settings\r\n\r\n  ⌕ Search\x1b[4;5H"),
        ),
        (
            "status",
            format!("{rule}\r\n  Status\r\n  esc to close\x1b[?25l"),
        ),
        (
            "asks with no rule after an empty row",
            format!("text\r\n{rule}\r\nAllow?\r\nesc to cancel\x1b[?25l"),
        ),
    ] {
        let mut m = TermModel::new(size, 100);
        m.feed(feed.as_bytes());
        assert_eq!(prompt_area(&m), None, "{name}");
    }
}

#[test]
fn only_an_empty_box_or_a_dim_suggestion_counts_as_empty() {
    assert!(prompt_is_empty(&recorded!("empty")));
    assert!(!prompt_is_empty(&recorded!("one")));
    assert!(!prompt_is_empty(&recorded!("several_top")));
    let mut m = recorded!("empty");
    m.feed("\x1b[16;3H\x1b[2mTry this\x1b[0m\x1b[16;3H".as_bytes());
    assert!(prompt_is_empty(&m));
}

#[test]
fn a_backslash_before_the_cursor_makes_enter_a_new_line() {
    let mut m = recorded!("empty");
    assert!(!enter_adds_a_line(&m));
    m.feed(b"a\\");
    assert!(enter_adds_a_line(&m));
}

#[test]
fn at_most_half_the_pane_is_pinned_and_the_cursor_stays_in_it() {
    let rows = |from, to, cursor, screen| pinned_rows(Line(from)..Line(to), Line(cursor), screen);
    assert_eq!(rows(14, 19, 15, 30), Some(14..19));
    assert_eq!(rows(11, 29, 12, 30), Some(12..27), "a long menu under it");
    assert_eq!(rows(10, 30, 28, 20), Some(20..30), "a long prompt");
    assert_eq!(rows(14, 19, 15, 1), None);
}

#[test]
fn output_while_scrolled_up_leaves_the_text_being_read() {
    let mut m = TermModel::new(GridSize { cols: 20, lines: 8 }, 100);
    for i in 0..30 {
        m.feed(format!("l{i}\r\n").as_bytes());
    }
    let rule = "─".repeat(20);
    m.feed(format!("{rule}\r\n❯ draft\r\n{rule}\x1b[A\x1b[3G").as_bytes());
    m.scroll_lines(12);
    let read = m.visible_top_line();
    assert!(pinned(&m).is_some());
    m.feed(format!("\x1b[B\r\nmore\r\nmore\r\n{rule}\r\n❯ draft\r\n{rule}\x1b[A").as_bytes());
    assert_eq!(m.visible_top_line(), read);
    assert!(pinned(&m).is_some());
}

#[test]
fn a_resize_keeps_the_box_or_gives_nothing() {
    let mut m = recorded!("several");
    let resize = |m: &mut TermModel, cols, lines| {
        m.resize(GridSize { cols, lines });
        let rows = pinned(m);
        if let Some(rows) = &rows {
            assert!(
                rows.len() <= lines / 2 && rows.end <= lines,
                "{cols}x{lines}"
            );
        }
        rows
    };
    // Narrower, before Claude draws again: the old rule wraps, so nothing is guessed.
    assert_eq!(resize(&mut m, 60, 30), None);
    assert!(resize(&mut m, 100, 30).is_some(), "back to the old width");
    resize(&mut m, 100, 12);
    resize(&mut m, 60, 30);
    let rule = "─".repeat(60);
    m.feed(
        format!("\x1b[2J\x1b[15;1H{rule}\r\n❯ draft\r\n{rule}\r\n  footer\x1b[16;8H").as_bytes(),
    );
    assert!(pinned(&m).is_some(), "drawn again at 60 columns");
}

/// Left, up, down and right, as one write.
fn arrows(left: usize, up: usize, down: usize, right: usize) -> Vec<u8> {
    [('D', left), ('A', up), ('B', down), ('C', right)]
        .into_iter()
        .map(|(code, n)| format!("\x1b[{code}").repeat(n))
        .collect::<String>()
        .into_bytes()
}

/// A box of `text` rows on a screen 40 wide, with the cursor at `col` of its row `row`.
fn typed(text: &[&str], row: usize, col: usize) -> TermModel {
    let mut m = TermModel::new(
        GridSize {
            cols: 40,
            lines: 20,
        },
        100,
    );
    let rule = "─".repeat(40);
    let mut screen = format!("\x1b[1;1H{rule}");
    for (i, line) in text.iter().enumerate() {
        screen += &format!("\x1b[{};1H{line}", i + 2);
    }
    screen += &format!("\x1b[{};1H{rule}\r\n  footer", text.len() + 2);
    screen += &format!("\x1b[{};{}H", row + 2, col + 1);
    m.feed(screen.as_bytes());
    m
}

#[test]
fn the_keys_for_each_recorded_prompt() {
    type Case = (&'static str, TermModel, (i32, usize), Option<[usize; 4]>);
    let cases: [Case; 18] = [
        ("empty", recorded!("empty"), (15, 2), None),
        ("help", recorded!("help"), (15, 2), None),
        (
            "after a question",
            recorded!("after_question"),
            (22, 2),
            None,
        ),
        ("shell mode", recorded!("bang"), (14, 2), None),
        ("pasted text", recorded!("pasted"), (14, 2), None),
        ("one", recorded!("one"), (15, 2), Some([27, 0, 0, 0])),
        (
            "one, the last",
            recorded!("one"),
            (15, 28),
            Some([1, 0, 0, 0]),
        ),
        (
            "several",
            recorded!("several"),
            (15, 2),
            Some([10, 2, 0, 0]),
        ),
        (
            "several, up",
            recorded!("several"),
            (16, 4),
            Some([10, 1, 0, 2]),
        ),
        (
            "several, on the row",
            recorded!("several"),
            (17, 2),
            Some([10, 0, 0, 0]),
        ),
        (
            "down",
            recorded!("several_top"),
            (17, 4),
            Some([10, 0, 2, 2]),
        ),
        (
            "wrapped",
            recorded!("narrow_wrap"),
            (7, 4),
            Some([4, 2, 0, 2]),
        ),
        ("commands", recorded!("slash"), (12, 2), Some([1, 0, 0, 0])),
        (
            "narrow commands",
            recorded!("narrow_slash"),
            (7, 2),
            Some([1, 0, 0, 0]),
        ),
        (
            "files menu",
            recorded!("at_menu"),
            (12, 2),
            Some([1, 0, 0, 0]),
        ),
        (
            "full screen",
            recorded!("full_two"),
            (25, 2),
            Some([3, 1, 0, 0]),
        ),
        (
            "after streaming",
            recorded!("stream_live"),
            (15, 2),
            Some([39, 0, 0, 0]),
        ),
        ("a dialog", recorded!("permission"), (15, 2), None),
    ];
    for (name, model, (line, col), expected) in cases {
        let expected = expected.map(|[l, u, d, r]| arrows(l, u, d, r));
        assert_eq!(cursor_keys(&model, line, col), expected, "{name}");
    }
}

#[test]
fn a_click_outside_the_typed_text_sends_nothing() {
    let m = recorded!("several");
    for (name, line, col) in [
        ("the mark", 15, 0),
        ("the indent", 16, 1),
        ("past the end", 16, 13),
        ("the upper rule", 14, 5),
        ("the lower rule", 18, 5),
        ("the footer", 19, 4),
        ("the text above", 8, 6),
        ("off the screen", 90, 2),
    ] {
        assert_eq!(cursor_keys(&m, line, col), None, "{name}");
    }
    let mut m = typed(&["❯ ab \x1b[2msuggested\x1b[0m"], 0, 4);
    assert_eq!(cursor_keys(&m, 1, 7), None, "a dim suggestion");
    assert_eq!(cursor_keys(&m, 1, 2), Some(arrows(2, 0, 0, 0)));
    m.feed(b"\x1b[?25l");
    assert_eq!(cursor_keys(&m, 1, 2), None, "no cursor, no box");
}

#[test]
fn a_wide_character_is_one_step() {
    let m = typed(&["❯ ab漢字cd", "  xx😀yy"], 1, 8);
    // Both halves of a wide character lead to it.
    for col in [6, 7] {
        assert_eq!(cursor_keys(&m, 1, col), Some(arrows(5, 1, 0, 3)));
    }
    assert_eq!(cursor_keys(&m, 1, 8), Some(arrows(5, 1, 0, 4)));
    assert_eq!(cursor_keys(&m, 2, 2), Some(arrows(5, 0, 0, 0)));
}

#[test]
fn joined_characters_on_either_row_send_nothing() {
    for odd in ["e\u{301}", "👨\u{200d}👩", "🇫🇮", "👍🏽", "❤\u{fe0f}"] {
        let row = format!("  {odd} z");
        let m = typed(&["❯ plain", &row], 1, 2);
        assert_eq!(cursor_keys(&m, 1, 2), None, "{odd:?} under the cursor");
        let m = typed(&["❯ plain", &row], 0, 2);
        assert_eq!(cursor_keys(&m, 2, 2), None, "{odd:?} clicked");
    }
}

#[test]
fn a_row_with_a_paste_placeholder_sends_nothing() {
    for rows in [
        ["❯ a [Pasted text #1 +11 lines] b", "  plain"],
        ["❯ a [Image #2] b", "  plain"],
        [
            "❯ a long line that ends in [Pasted",
            "  text #1 +11 lines] and on",
        ],
    ] {
        let m = typed(&rows, 1, 4);
        assert_eq!(cursor_keys(&m, 1, 2), None, "{rows:?}");
    }
    let m = typed(&["❯ [Pasted text #1 +11 lines]", "  one", "  two"], 2, 5);
    assert_eq!(cursor_keys(&m, 2, 2), Some(arrows(3, 1, 0, 0)));
    assert_eq!(cursor_keys(&m, 1, 2), None);
}

#[test]
fn an_open_file_menu_keeps_the_cursor_on_its_row() {
    let m = typed(&["❯ first", "  see @not"], 1, 10);
    assert_eq!(cursor_keys(&m, 1, 2), None);
    assert_eq!(cursor_keys(&m, 2, 2), Some(arrows(8, 0, 0, 0)));
    let m = typed(&["❯ first", "  see @not now"], 1, 14);
    assert_eq!(cursor_keys(&m, 1, 2), Some(arrows(12, 1, 0, 0)));
}

#[test]
fn the_keys_follow_the_cursor_mode_and_stop_at_two_thousand() {
    let mut m = typed(&["❯ ab"], 0, 4);
    m.feed(b"\x1b[?1h");
    assert_eq!(cursor_keys(&m, 1, 2), Some(b"\x1bOD\x1bOD".to_vec()));

    let size = GridSize {
        cols: 2100,
        lines: 8,
    };
    let mut m = TermModel::new(size, 10);
    let rule = "─".repeat(2100);
    let text = "a".repeat(2050);
    m.feed(format!("{rule}\r\n❯ {text}\r\n{rule}\x1b[2;2053H").as_bytes());
    assert_eq!(cursor_keys(&m, 1, 2), None, "2,050 keys");
    assert_eq!(cursor_keys(&m, 1, 52), Some(arrows(2000, 0, 0, 0)));
}

fn drawn(map: RowMap, model: &TermModel, line: i32) -> (i32, String) {
    (map.row(line), model.line_text(line))
}

#[test]
fn the_row_map_puts_a_new_sessions_prompt_area_on_the_bottom_edge() {
    let m = recorded!("empty");
    let map = RowMap::claude(&m);
    let (row, text) = drawn(map, &m, 18);
    assert!(text.contains("manual mode on"), "{text}");
    assert_eq!(row, 29);
    assert_eq!(map.row(1), 1, "the conversation stays at the top");
    assert_eq!(map.row(13), 13);
    assert_eq!(map.area_start(), Some(14));
    assert_eq!(RowMap::default().area_start(), None);
    for row in 14..25 {
        assert_eq!(map.line(row), None, "an empty row");
    }
    assert_eq!(map.row(14), 25, "the empty rows end above the box");
    assert_eq!(map.line(25), Some(14));
    for line in 0..19 {
        assert_eq!(map.line(map.row(line)), Some(line));
    }
}

#[test]
fn the_row_map_puts_a_dialog_on_the_bottom_edge() {
    for (name, model, start) in [
        ("permission", recorded!("permission"), 14),
        ("question", recorded!("question"), 18),
    ] {
        let map = RowMap::claude(&model);
        assert!(model.line_text(28).contains("sc to cancel"), "{name}");
        assert_eq!(map.row(28), 29, "{name}");
        assert_eq!(map.row(start - 1), start - 1, "{name}");
        assert_eq!(map.line(start), None, "{name}");
    }
}

#[test]
fn the_row_map_leaves_other_screens_as_they_are() {
    let size = GridSize { cols: 20, lines: 8 };
    let rule = "─".repeat(20);
    for (name, feed) in [
        ("shell", "$ ls\r\nfile\r\n$ ".to_owned()),
        (
            "config",
            format!("{rule}\r\n  Settings\r\n\r\n  ⌕ Search\x1b[4;5H"),
        ),
    ] {
        let mut m = TermModel::new(size, 100);
        m.feed(feed.as_bytes());
        assert_eq!(RowMap::claude(&m), RowMap::default(), "{name}");
    }
    for row in 0..8 {
        assert_eq!(RowMap::default().row(row), row);
        assert_eq!(RowMap::default().line(row), Some(row));
    }
}

#[test]
fn a_scrolled_up_screen_has_no_empty_rows() {
    let rule = "─".repeat(20);
    let history = "old\r\n".repeat(30);
    let mut m = TermModel::new(
        GridSize {
            cols: 20,
            lines: 10,
        },
        100,
    );
    m.feed(format!("{history}\x1b[2J\x1b[H{rule}\r\n❯ \r\n{rule}\x1b[2;3H").as_bytes());
    assert_ne!(RowMap::claude(&m), RowMap::default());
    m.scroll_lines(1);
    assert_eq!(RowMap::claude(&m), RowMap::default());
}

#[test]
fn the_row_map_moves_rows_cursor_and_marks() {
    let m = recorded!("empty");
    let mut snap = snapshot(&m, false, &Palette::default());
    let mut marks = [1, 15].map(|row| Mark {
        row,
        col: 0,
        cells: 1,
        current: false,
    });
    RowMap::claude(&m).place(&mut snap, &mut marks);
    assert_eq!(snap.rows[1].row, 1);
    assert_eq!(snap.rows[18].row, 29);
    assert_eq!(snap.cursor.map(|c| c.row), Some(26));
    assert_eq!(marks.map(|mark| mark.row), [1, 26]);
}
