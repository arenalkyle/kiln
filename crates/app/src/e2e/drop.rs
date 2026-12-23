//! Files that are pasted as paths (copied in the file manager) are typed into the terminal.
//! A pointer drop cannot be sent by this harness; it is checked by hand (MANUAL-CHECKS.md).

use std::path::PathBuf;

use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths};
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;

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

    // One file, with a space in its name: typed quoted, no Enter, so the line is still pending.
    let one = std::env::temp_dir().join("kiln drop one.txt");
    h.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![files(vec![one])],
        });
    });
    h.press(paste);
    h.wait_for("the first path", |_| {
        t.with_model(|m| screen(m).contains("one.txt"))
    });

    // Several, and one whose name has a line break: that one is left out, the others are typed.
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
}

/// The screen as one string: a wrapped line reads as one.
fn screen(m: &mut kiln_core::terminal::TermModel) -> String {
    (0..m.size().lines).map(|l| m.line_text(l as i32)).collect()
}
