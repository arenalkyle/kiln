//! Selecting, copying, pasting and Tab in a terminal of the real app: events dispatched at the
//! window, a real shell behind them.

use gpui::{
    ClipboardEntry, ClipboardItem, ClipboardString, Image, ImageFormat, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, PlatformInput, point, px,
};
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;

/// At `let row = t.with_model(|m|`: Double-click the word on the output line.
///
/// At `let at = point(px(0.0), gutter.top() + cell_h * …`: The height holds a little more than the
/// rows, so aim high in the row.
#[test]
fn double_click_copy_paste_and_tab() {
    let mut h = Harness::new("clipboard");
    let ws = h.open_workspace();
    std::fs::write(ws.root().join("zzzunique_file.txt"), "x").expect("a file to complete");
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let (view, t) = area.read_with(&h.cx, |a, _| {
        let id = a.active_terminal(MAIN_WINDOW).expect("a tab");
        (
            a.terminal_view(id).expect("view"),
            a.terminal(id).expect("terminal"),
        )
    });
    t.write(b"echo copyme\r");
    h.wait_for("the output", |_| {
        t.with_model(|m| m.has_line_anywhere("copyme"))
    });
    h.settle();

    let row = t.with_model(|m| {
        (0..m.size().lines)
            .find(|l| m.line_text(*l as i32) == "copyme")
            .expect("the line on screen")
    });
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let rows = t.with_model(|m| m.size().lines);
    let cell_h = gutter.size.height / rows as f32;
    let at = point(px(0.0), gutter.top() + cell_h * (row as f32 + 0.4));
    let left = view.read_with(&h.cx, |v, _| v.origin_x());
    let at = point(left + px(12.0), at.y);
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            click_count: 2,
            modifiers: Modifiers::default(),
            ..MouseDownEvent::default()
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            click_count: 2,
            ..MouseUpEvent::default()
        }),
    ] {
        h.update(|window, cx| window.dispatch_event(event, cx));
        h.settle();
    }
    assert_eq!(
        view.read_with(&h.cx, |v, _| v.selection_text()).as_deref(),
        Some("copyme")
    );

    let mac = cfg!(target_os = "macos");
    h.press(if mac { "cmd-c" } else { "ctrl-c" });
    let clipboard =
        h.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(clipboard.as_deref(), Some("copyme"));
    assert_eq!(view.read_with(&h.cx, |v, _| v.selection_text()), None);

    h.cx.update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("ls zzzu".into())));
    h.press(if mac { "cmd-v" } else { "ctrl-v" });
    h.wait_for("the pasted text", |_| {
        t.with_model(|m| screen(m).contains("ls zzzu"))
    });
    h.press("tab");
    h.wait_for("the completion", |_| {
        t.with_model(|m| screen(m).contains("zzzunique_file.txt"))
    });
}

#[test]
fn a_picture_is_saved_and_its_path_pasted_unless_there_is_text() {
    let mut h = Harness::new("paste-picture");
    h.open_workspace();
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let (t, pasted) = area.read_with(&h.cx, |a, _| {
        let id = a.active_terminal(MAIN_WINDOW).expect("a tab");
        (a.terminal(id).expect("terminal"), a.dirs().pasted_dir())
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
    let picture = || ClipboardEntry::Image(Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]));
    let saved = || std::fs::read_dir(&pasted).map_or(0, Iterator::count);

    h.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![
                ClipboardEntry::String(ClipboardString::new("echo words".into())),
                picture(),
            ],
        });
    });
    h.press(paste);
    h.wait_for("the text", |_| {
        t.with_model(|m| screen(m).contains("echo words"))
    });
    assert_eq!(saved(), 0);

    h.cx.update(|cx| {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![picture()],
        });
    });
    h.press(paste);
    h.wait_for("the path", |_| {
        t.with_model(|m| screen(m).contains("-1.png"))
    });
    assert_eq!(saved(), 1);
}

/// The screen as one string: a wrapped line reads as one.
pub(super) fn screen(m: &mut kiln_core::terminal::TermModel) -> String {
    (0..m.size().lines).map(|l| m.line_text(l as i32)).collect()
}
