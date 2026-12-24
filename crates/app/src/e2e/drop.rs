//! Files that are pasted as paths (copied in the file manager) are typed into the terminal.
//! A pointer drop cannot be sent by this harness; it is checked by hand (MANUAL-CHECKS.md).

use std::path::PathBuf;

use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths};
use kiln_core::layout::Axis;
use kiln_core::terminal::type_path::type_path;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use crate::terminal_window::drop_on_pane;

/// At `let one = std::env::temp_dir().join("kiln drop …`: One file, with a space in its name: typed
/// quoted, no Enter, so the line is still pending.
///
/// At `let two = …`: Several, and one whose name has a line break: that one is left out, the others
/// are typed.
///
/// At `let two = …`: Both pastes are still on one input line, the first one quoted: no Enter went
/// in between.
#[test]
fn copied_files_are_typed_as_their_paths_one_several_and_one_refused() {
    let mut h = Harness::new("drop-files");
    h.open_workspace();
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let t = area.read_with(&h.cx, |a, _| {
        let id = a.active_terminal(MAIN_WINDOW).expect("a tab");
        a.terminal(id).expect("terminal")
    });
    t.write(b"echo ready\r");
    h.wait_for("the shell", |_| {
        t.with_model(|m| m.has_line_anywhere("ready"))
    });
    let paste = if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    };
    let files = |paths: Vec<PathBuf>| {
        ClipboardEntry::ExternalPaths(ExternalPaths(paths.into_iter().collect()))
    };

    let one = std::env::temp_dir().join("kiln drop one.txt");
    let quoted = type_path(one.to_str().expect("utf-8"), t.path_reader()).expect("typed");
    h.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![files(vec![one])],
        });
    });
    h.press(paste);
    h.wait_for("the first path", |_| {
        t.with_model(|m| screen(m).contains("one.txt"))
    });

    let two = std::env::temp_dir().join("kiln-two.txt");
    let bad = PathBuf::from("bad\nname.txt");
    h.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![files(vec![two, bad])],
        });
    });
    h.press(paste);
    h.wait_for("the second path", |_| {
        t.with_model(|m| screen(m).contains("two.txt"))
    });
    t.with_model(|m| assert!(!screen(m).contains("bad")));
    let two = std::env::temp_dir().join("kiln-two.txt");
    let two = type_path(two.to_str().expect("utf-8"), t.path_reader()).expect("typed");
    let line = t.with_model(screen);
    assert!(
        squeezed(&line).contains(&squeezed(&format!("{quoted} {two}"))),
        "{line}"
    );
    let notice = area.read_with(&h.cx, |a, _| a.notice().map(str::to_owned));
    assert_eq!(
        notice.as_deref(),
        Some("1 dropped file(s) could not be typed")
    );
}

#[test]
fn a_drop_on_the_right_pane_of_a_split_focuses_it_and_types_there() {
    let mut h = Harness::new("drop-split");
    h.open_workspace();
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the split", |h| {
        area.read_with(&h.cx, |a, _| a.layout().panes().len() == 2)
    });
    let [(left, left_id), (right, right_id)] = area.read_with(&h.cx, |a, _| {
        let panes = a.layout().panes();
        [panes[0], panes[1]].map(|p| (p.id, p.active_tab().expect("a tab").terminal))
    });
    let (view, left_t, right_t) = area.read_with(&h.cx, |a, _| {
        (
            a.view(right_id).expect("view").clone(),
            a.terminal(left_id).expect("terminal"),
            a.terminal(right_id).expect("terminal"),
        )
    });
    h.cx.update(|cx| area.update(cx, |a, cx| a.focus_pane(MAIN_WINDOW, left, cx)));
    h.settle();

    let file = std::env::temp_dir().join("kiln-split.txt");
    h.update(|window, cx| drop_on_pane(&area, MAIN_WINDOW, right, &view, &[file], window, cx));
    h.wait_for("the path in the right pane", |_| {
        right_t.with_model(|m| screen(m).contains("split.txt"))
    });
    area.read_with(&h.cx, |a, _| assert_eq!(a.layout().focus(), right));
    left_t.with_model(|m| assert!(!screen(m).contains("split.txt")));
}

/// Without spaces: a line's end is trimmed where the input wraps.
fn squeezed(s: &str) -> String {
    s.split_whitespace().collect()
}

/// The screen as one string: a wrapped line reads as one.
fn screen(m: &mut kiln_core::terminal::TermModel) -> String {
    (0..m.size().lines).map(|l| m.line_text(l as i32)).collect()
}
