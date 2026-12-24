//! Maximise a pane: it fills the terminal area while the others keep their size, and the split
//! comes back by the key, the button, or a Session pressed in the bar.

use gpui::{Entity, point, px};
use kiln_core::layout::{Axis, PaneId};
use kiln_core::terminal::{GridSize, TerminalHandle};
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{active, area, click};
use crate::session_bar::rows;
use crate::terminal_area::TerminalArea;

const KEY: &str = if cfg!(target_os = "macos") {
    "cmd-shift-m"
} else {
    "ctrl-shift-m"
};

fn size(t: &TerminalHandle) -> GridSize {
    t.with_model(|m| m.size())
}

fn maximised(h: &mut Harness, area: &Entity<TerminalArea>) -> Option<PaneId> {
    area.read_with(&h.cx, |a, _| a.layout().maximised())
}

fn focused(h: &mut Harness, area: &Entity<TerminalArea>) -> PaneId {
    area.read_with(&h.cx, |a, _| a.layout().focus())
}

#[test]
fn a_pane_fills_the_area_until_a_session_in_a_hidden_one_is_pressed() {
    let mut h = Harness::new("maximise");
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let (left_id, left) = active(&mut h, &area);
    let first = focused(&mut h, &area);

    h.press(KEY);
    assert_eq!(maximised(&mut h, &area), None, "a single pane does nothing");

    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the second pane", |h| focused(h, &area) != first);
    let second = focused(&mut h, &area);
    let (_, right) = active(&mut h, &area);
    let (left_split, right_split) = (size(&left), size(&right));

    h.press(KEY);
    assert_eq!(maximised(&mut h, &area), Some(second));
    h.wait_for("the wide terminal", |_| {
        size(&right).cols > right_split.cols
    });
    let wide = size(&right);
    assert_eq!(size(&left), left_split, "a hidden terminal is not resized");

    // The key again.
    h.press(KEY);
    assert_eq!(maximised(&mut h, &area), None);
    h.wait_for("the split", |_| size(&right) == right_split);
    assert_eq!(size(&left), left_split);

    // The button at the top right of the pane.
    h.press(KEY);
    h.wait_for("the wide terminal", |_| size(&right) == wide);
    let bounds = area.read_with(&h.cx, |a, _| {
        a.pane_bounds().borrow()[&(MAIN_WINDOW, second)]
    });
    click(
        &mut h,
        point(bounds.right() - px(15.0), bounds.top() + px(15.0)),
    );
    assert_eq!(maximised(&mut h, &area), None);
    h.wait_for("the split", |_| size(&right) == right_split);

    // The other Session, pressed in the bar.
    h.press(KEY);
    h.wait_for("the wide terminal", |_| size(&right) == wide);
    let row = rows::BOUNDS
        .with_borrow(|r| r.get(&left_id).copied())
        .expect("an entry in the bar");
    click(&mut h, row.center());
    assert_eq!(maximised(&mut h, &area), None);
    assert_eq!(focused(&mut h, &area), first);
    h.wait_for("the split", |_| size(&right) == right_split);
    assert_eq!(size(&left), left_split);
    h.finish();
}

#[test]
fn a_file_pane_is_maximised_by_the_key_unless_it_has_a_preview() {
    let mut h = Harness::new("maximise-file");
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let open = |h: &mut Harness, name: &str| {
        let path = h.root.join("ws").join(name);
        std::fs::write(&path, "one\n").expect("a file");
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(&path, cx)))
            .expect("File tab");
        h.settle();
    };

    open(&mut h, "plain.txt");
    let pane = focused(&mut h, &area);
    h.press(KEY);
    assert_eq!(maximised(&mut h, &area), Some(pane));
    h.press(KEY);
    assert_eq!(maximised(&mut h, &area), None);

    // In markdown the key switches Formatted and Raw, as before.
    open(&mut h, "notes.md");
    h.press(KEY);
    assert_eq!(maximised(&mut h, &area), None);
    h.finish();
}
