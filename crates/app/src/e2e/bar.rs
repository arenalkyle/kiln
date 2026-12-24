//! The Session bar as the only tab list: every tab is there, and a click, the `x`, a middle click
//! and a drag do what a tab strip did.

use gpui::{
    Bounds, Entity, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, point, px,
};
use kiln_core::terminal::TerminalId;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{active, area, click, send};
use crate::session_bar::rows;
use crate::terminal_area::TerminalArea;

/// Where the bar last drew the entry of `id`.
fn row(id: TerminalId) -> Bounds<Pixels> {
    rows::BOUNDS
        .with_borrow(|r| r.get(&id).copied())
        .expect("an entry in the bar")
}

/// Near the right end of an entry, where its `x` is.
fn close_of(id: TerminalId) -> Point<Pixels> {
    let b = row(id);
    point(b.right() - px(14.0), b.center().y)
}

fn move_to(h: &mut Harness, position: Point<Pixels>, pressed: Option<MouseButton>) {
    send(
        h,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: pressed,
            ..MouseMoveEvent::default()
        }),
    );
}

fn tabs(h: &mut Harness, area: &Entity<TerminalArea>) -> Vec<TerminalId> {
    area.read_with(&h.cx, |a, _| a.windows().terminal_ids())
}

#[test]
fn every_tab_is_in_the_bar_and_it_switches_closes_and_splits() {
    let mut h = Harness::new("session-bar");
    h.open_workspace();
    let area = area(&mut h);
    // The header shows the shell's folder and branch: under the checkout both differ per run.
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_cwd(cwd);
            a.new_tab(MAIN_WINDOW, cx);
        })
    });
    h.settle();
    let (shell, t) = active(&mut h, &area);
    // A prompt still on its way would change the terminal between the screenshot's two captures.
    h.wait_for("the prompt", |_| {
        t.with_model(|m| {
            (0..m.size().lines).any(|l| m.line_text(l as i32).ends_with(['>', '$', '#', '%']))
        })
    });
    let path = h.root.join("ws/notes.txt");
    std::fs::write(&path, "one\n").expect("a file");
    h.cx.update(|cx| area.update(cx, |a, cx| a.open_file(&path, cx)))
        .expect("File tab");
    h.settle();
    let file = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("the File tab");
    h.screenshot_pending("session-bar");
    assert!(
        row(shell).top() < row(file).top(),
        "terminals come before other tabs"
    );

    // A hidden tab is shown by a click.
    click(&mut h, row(shell).center());
    assert_eq!(
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW)),
        Some(shell)
    );

    // Dragged onto the right edge of the pane: a split.
    let pane = area.read_with(&h.cx, |a, _| {
        let pane = a.layout().focus();
        a.pane_bounds().borrow()[&(MAIN_WINDOW, pane)]
    });
    let to = point(pane.right() - px(20.0), pane.center().y);
    let from = row(file).center();
    send(
        &mut h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    let held = Some(MouseButton::Left);
    move_to(&mut h, point(from.x + px(20.0), from.y), held);
    move_to(&mut h, to, held);
    send(
        &mut h,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    );
    assert_eq!(area.read_with(&h.cx, |a, _| a.summary().panes), 2);

    // The `x`, under the pointer.
    move_to(&mut h, close_of(file), None);
    click(&mut h, close_of(file));
    assert_eq!(tabs(&mut h, &area), [shell]);
    assert_eq!(area.read_with(&h.cx, |a, _| a.summary().panes), 1);

    // A middle click closes too.
    let position = row(shell).center();
    send(
        &mut h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Middle,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    assert_eq!(tabs(&mut h, &area), []);
    h.finish();
}
