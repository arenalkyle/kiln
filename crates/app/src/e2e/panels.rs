//! Panel sides in the main window: dragging the handles on both sides, and a window too narrow
//! for every open panel.

use gpui::{
    Focusable, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    Point, point, px,
};
use kiln_core::settings::{PanelSides, Side};

use super::Harness;
use super::shots::{fixture, sample_repo};
use crate::panel_sides::{Columns, DIVIDER, Panel, TERMINAL_MIN};

fn columns(h: &Harness) -> Columns {
    h.view.read_with(&h.cx, |v, _| v.columns_for_test())
}

fn width_of(h: &Harness, panel: Panel) -> Option<f32> {
    columns(h).all().find(|c| c.panel == panel).map(|c| c.width)
}

fn open_diff(h: &mut Harness) {
    let view = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.set_diff_panel_collapsed(false, cx)));
    h.settle();
}

fn send(h: &mut Harness, event: PlatformInput) {
    h.update(|window, cx| {
        window.dispatch_event(event, cx);
    });
    h.settle();
}

fn drag(h: &mut Harness, from: Point<gpui::Pixels>, to: Point<gpui::Pixels>) {
    send(
        h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    send(
        h,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }),
    );
    send(
        h,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: to,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    );
}

/// Drags the handle of `panel` until it is `to` wide.
fn resize_panel(h: &mut Harness, panel: Panel, to: f32) {
    let columns = columns(h);
    let window = h.update(|window, _| window.viewport_size().width.as_f32());
    let (side, list) = if columns.left.iter().any(|c| c.panel == panel) {
        (Side::Left, &columns.left)
    } else {
        (Side::Right, &columns.right)
    };
    let outer: f32 = list
        .iter()
        .take_while(|c| c.panel != panel)
        .map(|c| c.width + c.panel.divider())
        .sum();
    let width = width_of(h, panel).expect("shown");
    let x = |from_edge: f32| match side {
        Side::Left => px(from_edge),
        Side::Right => px(window - from_edge),
    };
    let handle = point(x(outer + width + DIVIDER / 2.0), px(350.0));
    drag(h, handle, point(x(outer + to), px(350.0)));
}

#[test]
fn a_handle_resizes_its_panel_on_either_side() {
    let mut h = Harness::sized("panel-drag", 2200.0);
    h.open_workspace();
    h.enable_tickets();
    open_diff(&mut h);
    let default = columns(&h);
    assert!(default.left.iter().any(|c| c.panel == Panel::Tickets));
    assert!(default.right.iter().any(|c| c.panel == Panel::Diff));

    resize_panel(&mut h, Panel::Tickets, 420.0);
    assert_eq!(width_of(&h, Panel::Tickets), Some(420.0));
    resize_panel(&mut h, Panel::Diff, 460.0);
    assert_eq!(width_of(&h, Panel::Diff), Some(460.0));

    let view = h.view.clone();
    let mirrored = PanelSides {
        tickets: Side::Right,
        diff: Side::Left,
        todo: Side::Left,
        ..PanelSides::default()
    };
    h.update(|window, cx| view.update(cx, |v, cx| v.set_panel_sides(mirrored, window, cx)));
    h.settle();
    let now = columns(&h);
    assert!(now.right.iter().any(|c| c.panel == Panel::Tickets));
    assert!(now.left.iter().any(|c| c.panel == Panel::Diff));
    assert_eq!(width_of(&h, Panel::Tickets), Some(420.0), "kept per panel");

    resize_panel(&mut h, Panel::Tickets, 320.0);
    assert_eq!(width_of(&h, Panel::Tickets), Some(320.0));
    resize_panel(&mut h, Panel::Diff, 380.0);
    assert_eq!(width_of(&h, Panel::Diff), Some(380.0));
}

#[test]
fn the_older_panel_gives_way_in_a_narrow_window_and_comes_back() {
    let mut h = Harness::sized("panel-room", 1000.0);
    h.open_workspace();
    h.enable_tickets();
    assert!(width_of(&h, Panel::Tickets).is_some());
    assert!(!tickets_hidden(&mut h));

    open_diff(&mut h);
    assert!(width_of(&h, Panel::Diff).is_some());
    assert!(width_of(&h, Panel::Tickets).is_none());
    assert!(tickets_hidden(&mut h), "closed for room");
    let taken: f32 = columns(&h).all().map(|c| c.width + c.panel.divider()).sum();
    assert!(1000.0 - taken >= TERMINAL_MIN, "{taken}");

    let view = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.toggle_sidebar(cx)));
    h.settle();
    assert!(width_of(&h, Panel::Tickets).is_some(), "asked for again");
    assert!(!tickets_hidden(&mut h));
    assert!(width_of(&h, Panel::Diff).is_none());
    assert!(!h.view.read_with(&h.cx, |v, _| v.sidebar_collapsed()));

    h.cx.update(|cx| view.update(cx, |v, cx| v.toggle_sidebar(cx)));
    h.settle();
    assert!(width_of(&h, Panel::Tickets).is_none());
    assert!(width_of(&h, Panel::Diff).is_some(), "there is room again");
}

/// Whether the terminal area believes the Tickets panel is off screen.
fn tickets_hidden(h: &mut Harness) -> bool {
    h.area().read_with(&h.cx, |a, _| a.sidebar_hidden())
}

fn set_todo(h: &mut Harness, open: bool) {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_todo_open(open, window, cx)));
    h.settle();
}

/// Whether the diff and the Todo panel believe they are on screen.
fn visible(h: &Harness) -> (bool, bool) {
    h.view.read_with(&h.cx, |v, cx| {
        (
            v.diff_panel().expect("diff sidebar").read(cx).is_visible(),
            v.todo_panel().expect("todo panel").read(cx).is_visible(),
        )
    })
}

#[test]
fn an_unfolded_diff_makes_the_others_give_way() {
    let mut h = Harness::sized("panel-unfold", 1300.0);
    h.open_workspace();
    h.enable_tickets();
    let repo = fixture("panel-unfold").join("shop");
    sample_repo(&repo);
    h.fake_shell(&repo, &["ready"]);
    open_diff(&mut h);
    set_todo(&mut h, true);

    let panel = h
        .view
        .read_with(&h.cx, |v, _| v.diff_panel().cloned())
        .expect("diff sidebar");
    // The Todo panel is newer, so the diff may have given way: bring it up again.
    open_diff(&mut h);
    h.wait_for("the changes", |h| {
        panel.read_with(&h.cx, |p, _| p.repos().iter().any(|r| !r.files.is_empty()))
    });
    let root = panel.read_with(&h.cx, |p, _| p.repos()[0].root.clone());
    h.cx.update(|cx| panel.update(cx, |p, cx| p.toggle_file(&root, "src/main.rs", cx)));
    h.settle();

    let diff = width_of(&h, Panel::Diff).expect("shown");
    assert!(diff > 600.0, "{diff}");
    let taken: f32 = columns(&h).all().map(|c| c.width + c.panel.divider()).sum();
    assert!(1300.0 - taken >= TERMINAL_MIN, "{taken}");
    assert!(width_of(&h, Panel::Todo).is_none());
    assert!(width_of(&h, Panel::Tickets).is_none());
}

#[test]
fn a_panel_that_gives_way_is_hidden_and_passes_the_keyboard_to_the_terminal() {
    let mut h = Harness::sized("panel-focus", 1000.0);
    h.open_workspace();
    h.enable_tickets();
    let dir = fixture("panel-focus");
    std::fs::create_dir_all(&dir).expect("folder");
    let id = h.fake_shell(&dir, &["ready"]);
    set_todo(&mut h, true);
    assert_eq!(visible(&h), (false, true));

    open_diff(&mut h);
    assert!(width_of(&h, Panel::Todo).is_none());
    assert_eq!(visible(&h), (true, false));
    let area = h.area();
    let terminal = area.read_with(&h.cx, |a, cx| {
        a.view(id).expect("view").read(cx).focus_handle(cx)
    });
    assert!(h.update(|window, _| terminal.is_focused(window)));

    let view = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.toggle_sidebar(cx)));
    h.settle();
    assert!(width_of(&h, Panel::Diff).is_none());
    assert_eq!(visible(&h), (false, false), "closed for room");
}
