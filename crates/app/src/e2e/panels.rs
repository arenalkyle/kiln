//! Panel sides in the main window: dragging the handles on both sides, and a window too narrow
//! for every open panel.

use gpui::{
    Entity, Focusable, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, Point, point, px,
};
use kiln_core::settings::{PanelSides, Side};
use kiln_core::ui_state::PanelWidths;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{active, area};
use super::settings::resize;
use super::shots::{fixture, sample_repo};
use crate::panel_sides::{Columns, DIVIDER, Panel, TERMINAL_MIN, limit};
use crate::session_bar::{Launch, rows};
use crate::settings_view::SettingsView;
use crate::top_bar::TopItem;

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

fn set_tickets(h: &mut Harness, open: bool) {
    let view = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.set_sidebar_collapsed(!open, cx)));
    h.settle();
}

fn set_ghosts(h: &mut Harness, open: bool) {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_ghosts_open(open, window, cx)));
    h.settle();
}

fn widths<const N: usize>(h: &Harness, panels: [Panel; N]) -> [f32; N] {
    panels.map(|p| width_of(h, p).unwrap_or_else(|| panic!("{p:?} is not shown")))
}

fn saved(h: &Harness, panel: Panel) -> (f32, f32) {
    PanelWidths::load(&h.dirs).0[panel.name()]
}

#[test]
fn diff_and_tickets_share_the_half() {
    let mut h = Harness::sized("panel-share", 1920.0);
    h.open_workspace();
    h.enable_tickets();
    set_tickets(&mut h, false);
    open_diff(&mut h);
    resize_panel(&mut h, Panel::Diff, 960.0);
    assert_eq!(widths(&h, [Panel::Diff]), [960.0]);

    set_tickets(&mut h, true);
    assert_eq!(widths(&h, [Panel::Tickets, Panel::Diff]), [480.0, 480.0]);
    set_todo(&mut h, true);
    let three = [Panel::Tickets, Panel::Diff, Panel::Todo];
    assert_eq!(widths(&h, three), [320.0, 320.0, 320.0]);
    set_todo(&mut h, false);
    assert_eq!(widths(&h, [Panel::Tickets, Panel::Diff]), [480.0, 480.0]);
    set_tickets(&mut h, false);
    assert_eq!(widths(&h, [Panel::Diff]), [960.0]);
}

#[test]
fn panels_never_take_more_than_half() {
    let mirrored = PanelSides {
        sessions: Side::Right,
        tickets: Side::Right,
        diff: Side::Left,
        todo: Side::Left,
        ghosts: Side::Left,
        ..PanelSides::default()
    };
    for (sides, name) in [
        (PanelSides::default(), "panel-half"),
        (mirrored, "panel-half-mirrored"),
    ] {
        let mut h = Harness::sized(name, 1920.0);
        h.open_workspace();
        h.enable_tickets();
        set_sides(&mut h, sides);
        for opened in 1..=4 {
            match opened {
                2 => open_diff(&mut h),
                3 => set_todo(&mut h, true),
                4 => set_ghosts(&mut h, true),
                _ => {}
            }
            for (window, fit) in [(1920.0, 4), (1200.0, 3), (900.0, 1)] {
                resize(&mut h, window, 700.0);
                let columns = columns(&h);
                let panels: Vec<f32> = columns
                    .all()
                    .filter(|c| c.panel != Panel::Sessions)
                    .map(|c| c.width)
                    .collect();
                let shown = opened.min(fit);
                let at = format!("{name}: {opened} opened at {window}: {panels:?}");
                assert_eq!(panels.len(), shown, "{at}");
                let sum: f32 = panels.iter().sum();
                assert!(sum <= limit(window, 68.0, shown) + 0.5, "{at}");
                let dividers = DIVIDER * panels.len() as f32;
                assert!(window - 68.0 - sum - dividers >= TERMINAL_MIN - 0.5, "{at}");
            }
            resize(&mut h, 1920.0, 700.0);
        }
    }
}

#[test]
fn a_handle_between_two_keeps_their_sum() {
    let mut h = Harness::sized("panel-pair", 1920.0);
    h.open_workspace();
    h.enable_tickets();
    set_sides(
        &mut h,
        PanelSides {
            diff: Side::Left,
            ..PanelSides::default()
        },
    );
    open_diff(&mut h);
    let pair = [Panel::Tickets, Panel::Diff];
    assert_eq!(widths(&h, pair), [300.0, 300.0]);
    resize_panel(&mut h, Panel::Tickets, 400.0);
    assert_eq!(widths(&h, pair), [400.0, 200.0]);
    resize_panel(&mut h, Panel::Tickets, 900.0);
    assert_eq!(widths(&h, pair), [400.0, 200.0]);
    assert_eq!(widths(&h, pair).iter().sum::<f32>(), 600.0);
}

fn lone_tickets_at_half(name: &str) -> Harness {
    let mut h = Harness::sized(name, 1920.0);
    h.open_workspace();
    h.enable_tickets();
    resize_panel(&mut h, Panel::Tickets, 1800.0);
    assert_eq!(widths(&h, [Panel::Tickets]), [960.0]);
    assert_eq!(saved(&h, Panel::Tickets), (960.0, 960.0));
    h
}

#[test]
fn one_panel_stops_at_half() {
    lone_tickets_at_half("panel-lone");
}

#[test]
fn a_smaller_window_draws_smaller_and_keeps_the_widths() {
    let mut h = lone_tickets_at_half("panel-smaller");
    resize(&mut h, 1200.0, 700.0);
    assert_eq!(widths(&h, [Panel::Tickets]), [600.0]);
    assert_eq!(saved(&h, Panel::Tickets), (960.0, 960.0));
    resize(&mut h, 1920.0, 700.0);
    assert_eq!(widths(&h, [Panel::Tickets]), [960.0]);
}

#[test]
fn todo_and_ghosts_resize_like_the_rest() {
    let mut h = Harness::sized("panel-todo-ghosts", 2200.0);
    h.open_workspace();
    set_sides(
        &mut h,
        PanelSides {
            ghosts: Side::Left,
            ..PanelSides::default()
        },
    );
    set_todo(&mut h, true);
    set_ghosts(&mut h, true);
    resize_panel(&mut h, Panel::Todo, 420.0);
    resize_panel(&mut h, Panel::Ghosts, 420.0);
    assert_eq!(widths(&h, [Panel::Todo, Panel::Ghosts]), [420.0, 420.0]);
}

#[test]
fn a_double_click_shares_evenly() {
    let mut h = Harness::sized("panel-even", 1920.0);
    h.open_workspace();
    h.enable_tickets();
    open_diff(&mut h);
    resize_panel(&mut h, Panel::Tickets, 260.0);
    resize_panel(&mut h, Panel::Diff, 700.0);
    let both = [Panel::Diff, Panel::Tickets];
    assert_eq!(widths(&h, both), [700.0, 260.0]);

    let window = h.update(|window, _| window.viewport_size().width.as_f32());
    let handle = point(px(window - 700.0 - DIVIDER / 2.0), px(350.0));
    for click_count in [1, 2] {
        send(
            &mut h,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: handle,
                click_count,
                ..MouseDownEvent::default()
            }),
        );
        send(
            &mut h,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: handle,
                click_count,
                ..MouseUpEvent::default()
            }),
        );
    }
    assert_eq!(widths(&h, both), [480.0, 480.0]);
    assert_eq!(saved(&h, Panel::Diff).0, 480.0);
}

fn focus_handle(h: &mut Harness, panel: Panel) {
    let view = h.view.clone();
    h.update(|window, cx| {
        let handle = view.read(cx).handle_focus_for_test(panel);
        window.focus(&handle, cx);
    });
    h.settle();
}

#[test]
fn a_focused_divider_takes_the_arrows_and_enter() {
    let mut h = Harness::sized("panel-keys", 1920.0);
    h.open_workspace();
    h.enable_tickets();
    assert_eq!(widths(&h, [Panel::Tickets]), [300.0]);
    focus_handle(&mut h, Panel::Tickets);
    h.press("right");
    assert_eq!(widths(&h, [Panel::Tickets]), [316.0]);
    assert_eq!(saved(&h, Panel::Tickets).0, 316.0);
    h.press("left");
    assert_eq!(widths(&h, [Panel::Tickets]), [300.0]);

    open_diff(&mut h);
    resize_panel(&mut h, Panel::Diff, 500.0);
    focus_handle(&mut h, Panel::Tickets);
    h.press("enter");
    let [tickets, diff] = widths(&h, [Panel::Tickets, Panel::Diff]);
    assert_eq!(tickets, diff);
}

#[test]
fn the_older_panel_gives_way_in_a_narrow_window_and_comes_back() {
    let mut h = Harness::sized("panel-room", 900.0);
    h.open_workspace();
    h.enable_tickets();
    assert!(width_of(&h, Panel::Tickets).is_some());
    assert!(!tickets_hidden(&mut h));

    open_diff(&mut h);
    assert!(width_of(&h, Panel::Diff).is_some());
    assert!(width_of(&h, Panel::Tickets).is_none());
    assert!(tickets_hidden(&mut h), "closed for room");
    let taken: f32 = columns(&h).all().map(|c| c.width + c.panel.divider()).sum();
    assert!(900.0 - taken >= TERMINAL_MIN, "{taken}");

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

fn set_sides(h: &mut Harness, sides: PanelSides) {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_panel_sides(sides, window, cx)));
    h.settle();
}

fn every_side(side: Side) -> PanelSides {
    PanelSides {
        sessions: side,
        tickets: side,
        diff: side,
        todo: side,
        ghosts: side,
        ..PanelSides::default()
    }
}

#[test]
fn the_bars_popover_and_menu_open_towards_the_middle_at_the_smallest_size() {
    let mut h = Harness::sized("panel-popovers", 1000.0);
    h.open_workspace();
    let dir = fixture("panel-popovers");
    std::fs::create_dir_all(&dir).expect("folder");
    let id = h.fake_shell(&dir, &["ready"]);
    resize(&mut h, 480.0, 320.0);

    for side in [Side::Left, Side::Right] {
        set_sides(&mut h, every_side(side));
        let bar = h
            .view
            .read_with(&h.cx, |v, _| v.session_bar().cloned())
            .expect("session bar");
        // The measured box is inside the popover's 1 px border.
        let check = |what: &str| {
            let at = rows::POPOVER.take();
            assert!(at.size.width > px(0.0), "{side:?} {what}");
            assert!(at.left() >= px(0.0) && at.right() <= px(480.0), "{at:?}");
            assert!(at.top() >= px(0.0) && at.bottom() <= px(320.0), "{at:?}");
            match side {
                Side::Left => assert_eq!(at.left(), px(68.0 + 1.0), "{what}"),
                Side::Right => assert_eq!(at.right(), px(412.0 - 1.0), "{what}"),
            }
        };
        h.update(|window, cx| {
            bar.update(cx, |b, cx| b.open_box(Launch::Claude, window, cx));
        });
        h.settle();
        check("start box");
        send_key(&mut h, "escape");

        let entry = rows::BOUNDS.with_borrow(|r| r[&id]);
        match side {
            Side::Left => assert!(entry.right() <= px(68.0), "{entry:?}"),
            Side::Right => assert!(entry.left() >= px(412.0), "{entry:?}"),
        }
        send(
            &mut h,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Right,
                position: entry.center(),
                click_count: 1,
                ..MouseDownEvent::default()
            }),
        );
        check("entry menu");
        send_key(&mut h, "escape");
    }
}

fn send_key(h: &mut Harness, key: &'static str) {
    h.press(key);
    h.settle();
}

#[test]
fn panels_on_each_side_are_pictured() {
    let mut h = Harness::sized("panel-sides", 2000.0);
    h.open_workspace();
    h.enable_tickets();
    open_diff(&mut h);
    set_todo(&mut h, true);
    h.screenshot_pending("panel-sides-default");
    for (side, name) in [(Side::Left, "left"), (Side::Right, "right")] {
        set_sides(&mut h, every_side(side));
        let drawn = columns(&h);
        assert_eq!(drawn.side(side).len(), 4, "{drawn:?}");
        h.screenshot_pending(&format!("panel-sides-{name}"));
    }
    h.finish();
}

#[test]
fn a_side_chosen_in_the_layout_section_shows_before_save() {
    let mut h = Harness::new("panel-save");
    h.open_workspace();
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    let page = view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.cx.update(|cx| {
        page.update(cx, |p, cx| {
            p.set_panel_side(Panel::Sessions, Side::Right, cx);
        });
    });
    h.settle();
    let on_right = |h: &Harness| columns(h).right.iter().any(|c| c.panel == Panel::Sessions);
    assert!(on_right(&h), "before Save");
    h.cx.update(|cx| page.update(cx, |p, cx| p.save(cx)));
    h.settle();
    assert!(on_right(&h));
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
fn an_unfolded_diff_changes_no_width() {
    let mut h = Harness::sized("panel-unfold", 1300.0);
    let ws = h.open_workspace();
    h.enable_tickets();
    let repo = fixture("panel-unfold").join("shop");
    sample_repo(&repo);
    let shell = h.fake_shell(&repo, &["ready"]);
    h.fake_edit(&ws, shell, &repo.join("src/main.rs"));
    open_diff(&mut h);
    set_todo(&mut h, true);

    let panel = h
        .view
        .read_with(&h.cx, |v, _| v.diff_panel().cloned())
        .expect("diff sidebar");
    h.wait_for("the changes", |h| {
        panel.read_with(&h.cx, |p, _| p.repos().iter().any(|r| !r.files.is_empty()))
    });
    let root = panel.read_with(&h.cx, |p, _| p.repos()[0].root.clone());
    let before = columns(&h);
    h.cx.update(|cx| panel.update(cx, |p, cx| p.toggle_file(&root, "src/main.rs", cx)));
    h.settle();

    assert!(panel.read_with(&h.cx, |p, _| p.is_unfolded()));
    assert_eq!(columns(&h), before);
}

#[test]
fn a_panel_that_gives_way_is_hidden_and_passes_the_keyboard_to_the_terminal() {
    let mut h = Harness::sized("panel-focus", 900.0);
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

pub(super) fn open_tab(h: &mut Harness) {
    let area = area(h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
}

pub(super) fn cols(h: &mut Harness) -> usize {
    let area = area(h);
    let (_, terminal) = active(h, &area);
    terminal.with_model(|m| m.size().cols)
}

fn press_settings_button(h: &mut Harness) {
    let at = h
        .view
        .read_with(&h.cx, |v, _| v.top_bounds.borrow()[&TopItem::Settings])
        .center();
    drag(h, at, at);
}

fn settings_page(h: &Harness) -> Option<Entity<SettingsView>> {
    h.view.read_with(&h.cx, |v, _| v.settings_view().cloned())
}

fn edit(h: &mut Harness) {
    let page = settings_page(h).expect("settings view");
    h.update(|window, cx| page.update(cx, |p, cx| p.set_agent_command("other", window, cx)));
    h.settle();
}

#[test]
fn settings_is_a_column_beside_narrower_terminals_and_a_page_without_room() {
    let mut h = Harness::sized("settings-column", 1400.0);
    h.open_workspace();
    open_tab(&mut h);
    let wide = cols(&mut h);

    press_settings_button(&mut h);
    let last = columns(&h).right.last().map(|c| (c.panel, c.width));
    assert_eq!(last, Some((Panel::Settings, 300.0)));
    h.wait_for("narrower terminals", |h| cols(h) < wide);
    let page = settings_page(&h).expect("settings view");
    let footer = page.read_with(&h.cx, |p, _| p.footer_bounds());
    assert_eq!(footer.size.width, px(299.0), "{footer:?}");

    resize_panel(&mut h, Panel::Settings, 420.0);
    assert_eq!(width_of(&h, Panel::Settings), Some(420.0));

    resize(&mut h, 600.0, 700.0);
    assert_eq!(width_of(&h, Panel::Settings), None);
    let footer = page.read_with(&h.cx, |p, _| p.footer_bounds());
    assert_eq!(footer.size.width, px(600.0), "a full page: {footer:?}");

    resize(&mut h, 1400.0, 700.0);
    assert_eq!(width_of(&h, Panel::Settings), Some(420.0));
    h.finish();
}

#[test]
fn the_settings_button_closes_the_column_and_asks_over_unsaved_edits() {
    let mut h = Harness::sized("settings-button", 1400.0);
    h.open_workspace();
    open_tab(&mut h);
    press_settings_button(&mut h);
    assert!(settings_page(&h).is_some());
    press_settings_button(&mut h);
    assert!(settings_page(&h).is_none(), "the second press closes");
    assert_eq!(width_of(&h, Panel::Settings), None);

    press_settings_button(&mut h);
    edit(&mut h);
    press_settings_button(&mut h);
    let page = settings_page(&h).expect("still open");
    assert!(page.read_with(&h.cx, |p, _| p.asking()));

    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    assert!(settings_page(&h).is_some(), "opening never closes");

    let area = area(&mut h);
    let (id, _) = active(&mut h, &area);
    h.update(|window, cx| {
        let view = area.read(cx).view(id).expect("view").clone();
        window.focus(&view.focus_handle(cx), cx);
    });
    h.settle();
    h.press("escape");
    h.press(if cfg!(target_os = "macos") {
        "cmd-s"
    } else {
        "ctrl-s"
    });
    let page = settings_page(&h).expect("the terminal keeps Esc and Ctrl+S");
    assert!(page.read_with(&h.cx, |p, _| p.asking()));
    h.finish();
}

#[test]
fn unsaved_settings_stay_while_other_panels_give_way() {
    let mut h = Harness::sized("settings-gives-way", 1000.0);
    h.open_workspace();
    h.enable_tickets();
    set_tickets(&mut h, false);
    press_settings_button(&mut h);
    open_diff(&mut h);
    set_tickets(&mut h, true);
    assert_eq!(
        width_of(&h, Panel::Settings),
        None,
        "saved: the oldest hides"
    );

    press_settings_button(&mut h);
    assert!(width_of(&h, Panel::Settings).is_some(), "shown again");
    edit(&mut h);
    set_tickets(&mut h, false);
    set_tickets(&mut h, true);
    open_diff(&mut h);
    h.cx.update(|cx| {
        h.view
            .update(cx, |v, cx| v.set_diff_panel_collapsed(true, cx))
    });
    h.settle();
    open_diff(&mut h);
    assert!(width_of(&h, Panel::Settings).is_some(), "not pushed out");
    let shown = columns(&h)
        .all()
        .filter(|c| c.panel != Panel::Sessions)
        .count();
    assert_eq!(shown, 2);
    h.finish();
}

#[test]
fn the_page_lays_itself_out_by_the_width_of_its_column() {
    let mut h = Harness::sized("settings-column-layout", 2200.0);
    h.open_workspace();
    h.settle();
    press_settings_button(&mut h);
    let page = settings_page(&h).expect("settings view");
    let left = |h: &Harness| {
        let footer = page.read_with(&h.cx, |p, _| p.footer_bounds());
        let content = page.read_with(&h.cx, |p, _| p.content_bounds());
        content.left() - footer.left()
    };
    assert_eq!(left(&h), px(0.0), "sections on top in a narrow column");
    resize_panel(&mut h, Panel::Settings, 900.0);
    assert!(left(&h) >= px(200.0), "sections beside in a wide one");
    h.finish();
}

#[test]
fn the_ticket_shortcuts_do_nothing_behind_a_full_page_settings() {
    let mut h = Harness::sized("settings-shortcuts-behind", 600.0);
    h.open_workspace();
    h.enable_tickets();
    set_tickets(&mut h, false);
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    let actions: [Box<dyn gpui::Action>; 2] = [
        Box::new(crate::sidebar::FocusQuickCreate),
        Box::new(crate::sidebar::FocusFilter),
    ];
    for action in actions {
        h.update(|window, cx| window.dispatch_action(action, cx));
        h.settle();
    }
    resize(&mut h, 1400.0, 700.0);
    assert_eq!(width_of(&h, Panel::Tickets), None);
    h.finish();
}

#[test]
fn the_unsaved_file_question_shows_over_a_full_page_settings() {
    let mut h = Harness::sized("settings-unsaved-file", 600.0);
    h.open_workspace();
    let (_, file) = super::files::open_text(&mut h, "notes.md", "one\n");
    h.update(|window, cx| file.update(cx, |v, cx| v.set_text("mine\n", window, cx)));
    h.settle();
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    edit(&mut h);
    assert!(view.read_with(&h.cx, |v, cx| v.settings_fills_window(cx)));

    let closed = h.update(|window, cx| view.update(cx, |v, cx| v.close_main(window, cx)));
    assert!(!closed);
    h.settle();
    assert!(!view.read_with(&h.cx, |v, cx| v.settings_fills_window(cx)));

    h.cx.update(|cx| file.update(cx, |v, cx| v.discard_and_close(cx)));
    h.settle();
    assert!(view.read_with(&h.cx, |v, cx| v.settings_fills_window(cx)));
    let page = settings_page(&h).expect("still open");
    assert_eq!(h.cx.update(|cx| page.read(cx).unsaved_count(cx)), 1);
    h.finish();
}
