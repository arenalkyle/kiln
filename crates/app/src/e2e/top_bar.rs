use gpui::{MouseButton, MouseMoveEvent, Pixels, PlatformInput, Point};
use kiln_core::settings::Settings;

use super::Harness;
use super::scroll::{down, up};
use crate::panel_sides::Panel;
use crate::top_bar::TopItem::{self, Diff, Ghosts, Mute, Search, Settings as Gear, Todo};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn change(h: &mut Harness, f: impl FnOnce(&mut Settings) + 'static) {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.change_settings(f, window, cx)));
    h.settle();
}

fn top(h: &mut Harness) -> Vec<TopItem> {
    h.view.read_with(&h.cx, |v, _| v.top_shown())
}

fn file(h: &Harness) -> Settings {
    Settings::load_from(&h.dirs).expect("settings")
}

fn centre(h: &mut Harness, item: TopItem) -> Point<Pixels> {
    h.view
        .read_with(&h.cx, |v, _| v.top_bounds.borrow()[&item])
        .center()
}

fn drag_to(h: &mut Harness, position: Point<Pixels>) {
    h.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                ..MouseMoveEvent::default()
            }),
            cx,
        );
    });
    h.settle();
}

#[test]
fn a_saved_order_and_a_hidden_button_are_read_back() {
    let mut h = Harness::new("top-bar-order");
    h.open_workspace();
    change(&mut h, |s| {
        s.top_bar.order = names(&[
            "ghosts", "search", "diff", "tickets", "todo", "mute", "settings",
        ]);
        s.top_bar.hidden = names(&["diff", "tickets"]);
    });
    let expected = [Ghosts, Search, Todo, Mute, Gear];
    assert_eq!(top(&mut h), expected);
    let saved = file(&h);
    assert_eq!(
        crate::top_bar::shown(
            &crate::top_bar::ordered(&saved.top_bar.order),
            &saved.top_bar.hidden,
            saved.tickets_enabled,
        ),
        expected
    );
}

#[test]
fn the_ghosts_button_shows_while_ghosts_are_off() {
    let mut h = Harness::new("top-bar-ghosts");
    h.open_workspace();
    assert!(!file(&h).ghosts.on);
    assert!(top(&mut h).contains(&Ghosts));
    change(&mut h, |s| s.top_bar.hidden = names(&["ghosts"]));
    assert!(!top(&mut h).contains(&Ghosts));
}

#[test]
fn the_settings_lines_move_hide_and_reset_the_buttons() {
    let mut h = Harness::new("top-bar-settings");
    h.open_workspace();
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.cx.update(|cx| {
        page.update(cx, |p, cx| {
            p.move_top_item(Ghosts, -1, cx);
            p.set_top_item(Diff, false, cx);
            p.set_top_item(Gear, false, cx);
            p.save(cx);
        });
    });
    h.settle();
    assert_eq!(top(&mut h), [Search, Ghosts, Todo, Mute, Gear]);
    assert_eq!(file(&h).top_bar.hidden, ["diff"]);

    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.reset("top_bar", window, cx);
            p.save(cx);
        });
    });
    h.settle();
    assert_eq!(top(&mut h), [Search, Diff, Todo, Ghosts, Mute, Gear]);
    let saved = file(&h).top_bar;
    assert!(saved.order.is_empty() && saved.hidden.is_empty());
}

#[test]
fn a_change_keeps_what_another_process_wrote() {
    let mut h = Harness::new("top-bar-merge");
    h.open_workspace();
    let mut other = file(&h);
    other.id_prefix = "ZZ".into();
    other.save_to(&h.dirs).expect("settings");
    change(&mut h, |s| s.top_bar.hidden = names(&["diff"]));
    let saved = file(&h);
    assert_eq!(saved.id_prefix, "ZZ");
    assert_eq!(saved.top_bar.hidden, ["diff"]);
    assert!(!top(&mut h).contains(&Diff));
}

#[test]
fn a_dragged_button_is_saved_without_a_click_and_escape_restores() {
    let mut h = Harness::new("top-bar-drag");
    h.open_workspace();
    let (from, to) = (centre(&mut h, Ghosts), centre(&mut h, Search));
    down(&mut h, from);
    drag_to(&mut h, to);
    assert_eq!(top(&mut h), [Ghosts, Search, Diff, Todo, Mute, Gear]);
    up(&mut h, to);
    assert_eq!(
        file(&h).top_bar.order,
        [
            "ghosts", "search", "diff", "tickets", "todo", "mute", "settings"
        ]
    );
    assert!(
        h.view
            .read_with(&h.cx, |v, _| !v.columns_for_test().contains(Panel::Ghosts))
    );

    let (from, to) = (centre(&mut h, Todo), centre(&mut h, Ghosts));
    down(&mut h, from);
    drag_to(&mut h, to);
    assert_eq!(top(&mut h), [Todo, Ghosts, Search, Diff, Mute, Gear]);
    h.press("escape");
    assert_eq!(top(&mut h), [Ghosts, Search, Diff, Todo, Mute, Gear]);
    up(&mut h, from);
    assert_eq!(file(&h).top_bar.order[0], "ghosts");
    assert_eq!(top(&mut h), [Ghosts, Search, Diff, Todo, Mute, Gear]);
}
