//! A file opened from a terminal of the real app: it takes its own pane and leaves the terminal.

use gpui::{Entity, MouseUpEvent};
use gpui::{Focusable, Modifiers, MouseButton, MouseDownEvent, PlatformInput, point, px};
use kiln_core::layout::TabSpec;
use kiln_core::terminal::TerminalId;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::area;
use crate::file_view::Prompt;
use crate::terminal_area::TerminalArea;

/// A left click on the `x` at the right end of the header of the File tab `file`.
fn click_x(h: &mut Harness, area: &Entity<TerminalArea>, file: TerminalId) {
    let pane = area.read_with(&h.cx, |a, _| {
        let pane = a.layout().pane_of(file).expect("a pane");
        a.pane_bounds().borrow()[&(MAIN_WINDOW, pane)]
    });
    // The header's padding, then half of the button.
    let at = point(pane.right() - px(22.0), pane.top() + px(18.0));
    for event in [
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    ] {
        h.update(|window, cx| window.dispatch_event(event, cx));
        h.settle();
    }
}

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
    // Input ahead of the prompt is echoed twice, which the screenshot would show.
    h.wait_for("the prompt", |_| {
        t.with_model(|m| {
            (0..m.size().lines).any(|l| {
                m.line_text(l as i32)
                    .trim_end()
                    .ends_with(['>', '$', '#', '%'])
            })
        })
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

    // Unsaved edits: the `x` asks.
    h.update(|window, cx| view.update(cx, |v, cx| v.set_text("two\n", window, cx)));
    h.settle();
    click_x(&mut h, &area, file);
    assert_eq!(
        view.read_with(&h.cx, |v, _| v.prompt()),
        Some(Prompt::Close)
    );
    assert_eq!(area.read_with(&h.cx, |a, _| a.summary().panes), 2);
    h.update(|window, cx| view.update(cx, |v, cx| v.set_text("one\n", window, cx)));
    h.settle();
    click_x(&mut h, &area, file);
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

#[test]
fn a_tab_brought_up_never_covers_a_terminal() {
    let mut h = Harness::sized("file-uncover", 1600.0);
    let ws = h.open_workspace();
    let [one, two] = ["one.txt", "two.txt"].map(|name| {
        let path = ws.root().join(name);
        std::fs::write(&path, "x\n").expect("a file");
        path
    });
    let area = area(&mut h);
    // As restored files: in the main pane, then a terminal joins them.
    let (file, shell) = h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let file = a.open_tab(MAIN_WINDOW, TabSpec::file_tab(&one), cx);
            let shell = a.open_tab(MAIN_WINDOW, TabSpec::default(), cx);
            (file.expect("a File tab"), shell.expect("a terminal"))
        })
    });
    h.settle();
    let check = |h: &mut Harness, shown: TerminalId| {
        area.read_with(&h.cx, |a, _| {
            let layout = a.layout();
            let front = |id| {
                let pane = layout.pane(layout.pane_of(id).expect("in the layout"));
                pane.and_then(|p| p.active_tab()).map(|t| t.terminal)
            };
            assert_eq!(front(shell), Some(shell), "the terminal is covered");
            assert_eq!(front(shown), Some(shown));
            assert_eq!(a.summary().panes, 2);
        });
    };
    // The Session bar.
    h.cx.update(|cx| area.update(cx, |a, cx| a.show_numbered(MAIN_WINDOW, file, cx)));
    h.settle();
    check(&mut h, file);

    // A tab behind another file, with the terminal's pane focused, stays in its pane.
    h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(&two, cx)))
        .expect("a second File tab");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.activate(shell, cx);
            a.show_numbered(MAIN_WINDOW, file, cx);
        })
    });
    h.settle();
    check(&mut h, file);
}
