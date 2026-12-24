#![allow(clippy::unwrap_used)]

use super::super::GridSize;
use super::*;

/// Screens recorded from Claude Code 2.1.358, with paths, plan and lists made neutral. The first
/// line is `cols rows cursor_row cursor_col shown|hidden`, then `row|text`.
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
