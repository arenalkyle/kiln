//! Settings changed beside the open Settings column are shown by it and survive its Save.

use gpui::Entity;
use kiln_core::Settings;

use super::Harness;
use super::ghosts::{emit, open_panel};
use super::scroll::{down, up};
use super::top_bar::{centre, drag_to};
use crate::ghosts_panel::GhostsEvent;
use crate::settings_view::SettingsView;
use crate::top_bar::TopItem::{self, Diff, Ghosts, Mute, Search, Todo};

fn harness(name: &str) -> Harness {
    let mut h = Harness::sized(name, 1400.0);
    h.open_workspace();
    h
}

fn open(h: &mut Harness) -> Entity<SettingsView> {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    h.view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view")
}

fn edit_command(h: &mut Harness, page: &Entity<SettingsView>) {
    h.update(|window, cx| page.update(cx, |p, cx| p.set_agent_command("other", window, cx)));
    h.settle();
}

fn save(h: &mut Harness, page: &Entity<SettingsView>) -> Settings {
    h.cx.update(|cx| page.update(cx, |p, cx| p.save(cx)));
    h.settle();
    let saved = Settings::load_from(&h.dirs).expect("settings");
    assert_eq!(saved.agent_command, "other", "the page's edit");
    saved
}

fn shown(h: &mut Harness, page: &Entity<SettingsView>) -> (Settings, usize) {
    h.cx.update(|cx| {
        let page = page.read(cx);
        (page.shown_settings(cx), page.unsaved_count(cx))
    })
}

fn drag_button(h: &mut Harness, item: TopItem, over: TopItem) {
    let (from, to) = (centre(h, item), centre(h, over));
    down(h, from);
    drag_to(h, to);
    up(h, to);
}

#[test]
fn ghosts_turned_off_in_their_panel_stay_off() {
    let mut h = harness("beside-ghosts");
    let panel = open_panel(&mut h);
    emit(&mut h, &panel, GhostsEvent::SetOn(true));
    let page = open(&mut h);
    emit(&mut h, &panel, GhostsEvent::SetOn(false));
    let (page_shows, unsaved) = shown(&mut h, &page);
    assert!(!page_shows.ghosts.on, "the page shows the current value");
    assert_eq!(unsaved, 0);
    edit_command(&mut h, &page);
    assert!(!save(&mut h, &page).ghosts.on);
    h.finish();
}

#[test]
fn models_chosen_in_the_ghosts_panel_stay() {
    let mut h = harness("beside-models");
    let panel = open_panel(&mut h);
    let page = open(&mut h);
    emit(&mut h, &panel, GhostsEvent::SetBuild("haiku".into()));
    emit(&mut h, &panel, GhostsEvent::SetReview("opus".into()));
    let (page_shows, unsaved) = shown(&mut h, &page);
    let models = |s: &Settings| (s.models.build.clone(), s.models.review.clone());
    let chosen = ("haiku".to_owned(), "opus".to_owned());
    assert_eq!(models(&page_shows), chosen);
    assert_eq!(unsaved, 0);
    edit_command(&mut h, &page);
    assert_eq!(models(&save(&mut h, &page)), chosen);
    h.finish();
}

#[test]
fn a_dragged_top_bar_order_stays() {
    let mut h = harness("beside-top-bar");
    let page = open(&mut h);
    drag_button(&mut h, Ghosts, Search);
    let dragged = Settings::load_from(&h.dirs)
        .expect("settings")
        .top_bar
        .order;
    assert!(!dragged.is_empty(), "the drag was saved");
    let (page_shows, unsaved) = shown(&mut h, &page);
    assert_eq!(page_shows.top_bar.order, dragged);
    assert_eq!(unsaved, 0);
    edit_command(&mut h, &page);
    assert_eq!(save(&mut h, &page).top_bar.order, dragged);
    h.finish();
}

#[test]
fn an_order_changed_on_the_page_and_beside_it_is_the_pages() {
    let mut h = harness("beside-same-row");
    let page = open(&mut h);
    h.cx.update(|cx| page.update(cx, |p, cx| p.move_top_item(Diff, -1, cx)));
    h.settle();
    drag_button(&mut h, Mute, Todo);
    edit_command(&mut h, &page);
    let order = save(&mut h, &page).top_bar.order;
    let shown = crate::top_bar::ordered(&order);
    assert_eq!(
        shown[..4],
        [Diff, Search, crate::top_bar::TopItem::Tickets, Todo]
    );
    h.finish();
}

/// A writer the page is not told about.
#[test]
fn a_save_keeps_what_the_page_did_not_change() {
    let mut h = harness("beside-untold");
    let page = open(&mut h);
    let view = h.view.clone();
    h.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.change_settings(|s| s.keep_awake = !s.keep_awake, window, cx)
        });
    });
    h.settle();
    let current = Settings::load_from(&h.dirs).expect("settings").keep_awake;
    edit_command(&mut h, &page);
    assert_eq!(save(&mut h, &page).keep_awake, current);
    h.finish();
}
