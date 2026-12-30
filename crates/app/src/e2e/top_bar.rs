use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext, Empty, MouseButton, MouseMoveEvent, Pixels, PlatformInput, Point, point, px, size,
};
use kiln_core::settings::Settings;

use super::Harness;
use super::scroll::{down, up};
use crate::bar_menu::{BarItem, MenuEntry, Toggle};
use crate::ghosts_model::Snapshot;
use crate::panel_sides::Panel;
use crate::terminal_area::AreaEvent;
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

pub(super) fn centre(h: &mut Harness, item: TopItem) -> Point<Pixels> {
    h.view
        .read_with(&h.cx, |v, _| v.top_bounds.borrow()[&item])
        .center()
}

pub(super) fn drag_to(h: &mut Harness, position: Point<Pixels>) {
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

fn frames(h: &mut Harness, count: usize) {
    for _ in 0..count {
        h.cx.advance_clock(Duration::from_nanos(16_666_667));
        h.cx.run_until_parked();
        h.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        h.cx.run_until_parked();
    }
}

fn renders_in_a_second(h: &mut Harness, working: usize, reduce_motion: bool) -> usize {
    h.cx.update(|cx| cx.set_reduce_motion(reduce_motion));
    let area = super::sessions::area(h);
    let snapshot = Snapshot {
        running: working,
        ..Snapshot::default()
    };
    h.update(|_, cx| area.update(cx, |a, cx| a.set_ghosts(snapshot, cx)));
    h.settle();
    frames(h, 300);
    let before = h.view.read_with(&h.cx, |v, _| v.renders);
    frames(h, 60);
    h.view.read_with(&h.cx, |v, _| v.renders) - before
}

#[test]
fn the_mark_redraws_the_window_only_a_few_times_a_second() {
    let mut h = Harness::new("top-bar-renders");
    h.open_workspace();
    let idle = renders_in_a_second(&mut h, 0, false);
    let still = renders_in_a_second(&mut h, 2, true);
    let moving = renders_in_a_second(&mut h, 2, false);
    eprintln!("e2e: renders in a second: idle {idle}, still {still}, moving {moving}");
    assert_eq!(idle, 0, "no Ghost working");
    assert_eq!(still, 0, "reduced motion");
    assert!((5..=7).contains(&moving), "{moving} renders in a second");
}

#[test]
fn a_name_kiln_does_not_know_stays_through_a_drag_and_a_move() {
    let mut h = Harness::new("top-bar-unknown");
    h.open_workspace();
    change(&mut h, |s| {
        s.top_bar.order = names(&["search", "bogus", "diff"])
    });
    let (from, to) = (centre(&mut h, Ghosts), centre(&mut h, Search));
    down(&mut h, from);
    drag_to(&mut h, to);
    up(&mut h, to);
    assert_eq!(
        file(&h).top_bar.order,
        [
            "ghosts", "search", "bogus", "diff", "tickets", "todo", "mute", "settings"
        ]
    );

    let view = h.view.clone();
    for reset in [false, true] {
        h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
        h.settle();
        let page = h
            .view
            .read_with(&h.cx, |v, _| v.settings_view().cloned())
            .expect("settings view");
        h.update(|window, cx| {
            page.update(cx, |p, cx| {
                if reset {
                    p.reset("top_bar", window, cx);
                } else {
                    p.move_top_item(Diff, -1, cx);
                }
                p.save(cx);
            });
        });
        h.settle();
        let expected: &[&str] = if reset {
            &[]
        } else {
            &[
                "ghosts", "diff", "search", "bogus", "tickets", "todo", "mute", "settings",
            ]
        };
        assert_eq!(file(&h).top_bar.order, expected);
    }
}

#[test]
fn a_reset_clears_an_unknown_name_in_the_default_order() {
    let mut h = Harness::new("top-bar-reset-unknown");
    h.open_workspace();
    change(&mut h, |s| s.top_bar.order = names(&["bogus"]));
    let view = h.view.clone();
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
    assert!(file(&h).top_bar.order.is_empty());
}

fn keys_that_reach_the_app(h: &mut Harness) -> Rc<Cell<usize>> {
    let seen = Rc::new(Cell::new(0));
    let count = seen.clone();
    h.cx.update(|cx| {
        cx.observe_keystrokes(move |_, _, _| count.set(count.get() + 1))
            .detach();
    });
    seen
}

#[test]
fn leaving_the_window_ends_a_drag_without_saving() {
    let mut h = Harness::new("top-bar-leave");
    h.open_workspace();
    h.update(|window, _| window.activate_window());
    h.settle();
    let keys = keys_that_reach_the_app(&mut h);
    let start = [Search, Diff, Todo, Ghosts, Mute, Gear];

    let (from, to) = (centre(&mut h, Ghosts), centre(&mut h, Search));
    down(&mut h, from);
    drag_to(&mut h, to);
    assert_ne!(top(&mut h), start);
    let other =
        h.cx.open_window(size(px(200.0), px(200.0)), |_, cx| cx.new(|_| Empty))
            .expect("window");
    h.cx.update_window(other.into(), |_, window, _| window.activate_window())
        .expect("window");
    h.settle();
    assert_eq!(top(&mut h), start);
    assert!(file(&h).top_bar.order.is_empty());
    h.press("escape");
    assert_eq!(keys.get(), 1);
    up(&mut h, to);
    assert!(file(&h).top_bar.order.is_empty());

    h.update(|window, _| window.activate_window());
    h.settle();
    down(&mut h, from);
    drag_to(&mut h, to);
    assert_ne!(top(&mut h), start);
    up(&mut h, point(px(-20.0), px(-20.0)));
    assert_eq!(top(&mut h), start);
    assert!(file(&h).top_bar.order.is_empty());
    h.press("escape");
    assert_eq!(keys.get(), 2);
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

#[test]
fn the_menu_key_opens_the_list_of_a_focused_button() {
    let mut h = Harness::new("top-bar-menu-key");
    h.open_workspace();
    let view = h.view.clone();
    let diff = view.read_with(&h.cx, |v, _| v.top_focus[Diff as usize].clone());
    let button = diff.clone();
    h.update(|window, cx| window.focus(&button, cx));
    h.settle();
    let open = |h: &mut Harness| h.view.read_with(&h.cx, |v, cx| v.bar_menu.read(cx).item());

    h.press("shift-f10");
    assert_eq!(open(&mut h), Some(Some(BarItem::Top(Diff))));
    h.press("escape");
    assert_eq!(open(&mut h), None);
    let back = h.update(|window, _| diff.is_focused(window));
    assert!(back, "Diff is focused again");
}

#[test]
fn a_choice_in_a_bar_list_survives_the_save_of_an_open_settings_page() {
    let mut h = Harness::new("top-bar-choice-save");
    h.open_workspace();
    change(&mut h, |s| s.top_bar.hidden = names(&["todo"]));
    let before = file(&h);
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.cx.update(|cx| {
        page.update(cx, |p, cx| {
            p.set_top_item(Ghosts, false, cx);
            p.set_status_item("model", false, cx);
        });
    });

    let toggle = |setting| MenuEntry::Toggle {
        setting,
        label: "",
        on: false,
    };
    let area = super::sessions::area(&mut h);
    for entry in [
        MenuEntry::Hide(BarItem::Top(Diff)),
        MenuEntry::Show {
            item: BarItem::Top(Todo),
            label: "",
            shown: false,
            locked: false,
        },
        MenuEntry::Hide(BarItem::Status("spend")),
        toggle(Toggle::Ghosts),
        toggle(Toggle::Sounds),
        toggle(Toggle::Notifications),
        toggle(Toggle::ResultCards),
    ] {
        h.cx.update(|cx| area.update(cx, |_, cx| cx.emit(AreaEvent::BarChoice(entry))));
        h.settle();
    }

    assert_eq!(h.cx.update(|cx| page.read(cx).unsaved_count(cx)), 2);
    h.cx.update(|cx| page.update(cx, |p, cx| p.save(cx)));
    h.settle();
    let saved = file(&h);
    assert_eq!(saved.top_bar.hidden, ["diff", "ghosts"]);
    for name in ["model", "spend"] {
        assert!(saved.status_bar_hidden.iter().any(|h| h == name), "{name}");
    }
    assert_eq!(saved.ghosts.on, !before.ghosts.on);
    assert_eq!(saved.sounds, !before.sounds);
    assert_eq!(saved.notifications, !before.notifications);
    assert_eq!(saved.result_cards, !before.result_cards);
    h.finish();
}
