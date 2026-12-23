//! A file opened from a terminal of the real app: it takes its own pane and leaves the terminal.

use gpui::{Focusable, Modifiers, MouseButton, MouseDownEvent, PlatformInput, point, px};
use kiln_core::layout::TabSpec;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::area;

/// Ctrl+clicks a path in a terminal of a window `width` wide, closes the file with its `x`, and
/// returns whether the file's pane was at the right of the terminal (else below it).
fn open_and_close(name: &str, width: f32) -> bool {
    let mut h = Harness::sized(name, width);
    h.open_workspace();
    let folder = h.neutral().join("work");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("zzznote.txt"), "one\n").expect("a file");
    let area = area(&mut h);
    let spec = TabSpec {
        cwd: Some(std::fs::canonicalize(&folder).expect("folder")),
        ..TabSpec::default()
    };
    let shell =
        h.cx.update(|cx| area.update(cx, |a, cx| a.open_tab(MAIN_WINDOW, spec, cx)))
            .expect("a terminal");
    h.settle();
    let (view, t) = area.read_with(&h.cx, |a, _| {
        (
            a.terminal_view(shell).expect("view"),
            a.terminal(shell).expect("terminal"),
        )
    });
    t.write(b"echo zzznote.txt\r");
    h.wait_for("the output", |_| {
        t.with_model(|m| m.has_line_anywhere("zzznote.txt"))
    });
    h.settle();

    let (row, rows) = t.with_model(|m| {
        let rows = m.size().lines;
        let row = (0..rows)
            .find(|l| m.line_text(*l as i32) == "zzznote.txt")
            .expect("the line on screen");
        (row, rows)
    });
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let left = view.read_with(&h.cx, |v, _| v.origin_x());
    // The height holds a little more than the rows, so aim high in the row.
    let cell_h = gutter.size.height / rows as f32;
    let at = point(left + px(12.0), gutter.top() + cell_h * (row as f32 + 0.4));
    h.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                click_count: 1,
                modifiers: Modifiers::secondary_key(cx),
                ..MouseDownEvent::default()
            }),
            cx,
        )
    });
    h.wait_for("the file's pane", |h| {
        area.read_with(&h.cx, |a, _| a.summary().panes) == 2
    });
    h.settle();

    let (file, view, beside) = area.read_with(&h.cx, |a, _| {
        let file = a.active_terminal(MAIN_WINDOW).expect("a tab");
        let layout = a.layout();
        let front = |id| {
            let pane = layout.pane(layout.pane_of(id).expect("in the layout"));
            pane.and_then(|p| p.active_tab()).map(|t| t.terminal)
        };
        assert_eq!(front(shell), Some(shell), "the terminal is covered");
        let bounds = a.pane_bounds();
        let bounds = bounds.borrow();
        let of = |id| bounds[&(MAIN_WINDOW, layout.pane_of(id).expect("a pane"))];
        assert!(of(shell).size.width > px(0.0) && of(shell).size.height > px(0.0));
        (
            file,
            a.file_view(file).expect("a File tab").clone(),
            of(file).left() >= of(shell).right(),
        )
    });
    h.screenshot_pending(name);

    h.cx.update(|cx| view.update(cx, |v, cx| v.close(cx)));
    h.settle();
    area.read_with(&h.cx, |a, _| {
        assert_eq!(a.summary().panes, 1);
        assert_eq!(a.active_terminal(MAIN_WINDOW), Some(shell));
        assert!(a.file_view(file).is_none());
    });
    let terminal = area.read_with(&h.cx, |a, _| a.terminal_view(shell).expect("view"));
    assert!(
        h.update(|window, cx| terminal.focus_handle(cx).is_focused(window)),
        "the focus is not back in the terminal"
    );
    h.finish();
    beside
}

#[test]
fn a_clicked_path_opens_beside_the_terminal() {
    assert!(open_and_close("file-beside", 1600.0));
}

#[test]
fn a_narrow_window_opens_it_below() {
    assert!(!open_and_close("file-below", 800.0));
}
