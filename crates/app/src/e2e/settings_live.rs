//! Look settings show on the window before Save, Save keeps the column open, and only a question
//! on screen moves a full-page Settings aside.

use gpui::{Entity, MouseButton, MouseDownEvent, Pixels, PlatformInput, Point};
use gpui_component::{Theme, ThemeMode};
use kiln_core::Settings;
use kiln_core::settings::{Side, ThemeChoice};

use super::Harness;
use super::panels::{cols, open_tab};
use super::scroll::{down, up};
use super::sessions::area;
use super::top_bar::{centre, drag_to};
use crate::bar_menu::{BarItem, MenuEntry};
use crate::file_view::Prompt;
use crate::panel_sides::Panel;
use crate::settings_view::SettingsView;
use crate::terminal_area::AreaEvent;
use crate::terminal_view::TerminalFontSize;
use crate::top_bar::TopItem;

fn open(h: &mut Harness) -> Entity<SettingsView> {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    h.settle();
    page(h).expect("settings view")
}

fn page(h: &Harness) -> Option<Entity<SettingsView>> {
    h.view.read_with(&h.cx, |v, _| v.settings_view().cloned())
}

fn file(h: &Harness) -> Settings {
    Settings::load_from(&h.dirs).expect("settings")
}

fn edit(
    h: &mut Harness,
    page: &Entity<SettingsView>,
    f: impl FnOnce(&mut SettingsView, &mut gpui::Window, &mut gpui::Context<SettingsView>),
) {
    h.update(|window, cx| page.update(cx, |p, cx| f(p, window, cx)));
    h.settle();
}

fn save(h: &mut Harness, page: &Entity<SettingsView>) {
    h.cx.update(|cx| page.update(cx, |p, cx| p.save(cx)));
    h.settle();
}

fn close(h: &mut Harness, page: &Entity<SettingsView>) {
    edit(h, page, |p, window, cx| p.request_close(window, cx));
}

fn discard(h: &mut Harness, page: &Entity<SettingsView>) {
    close(h, page);
    assert!(page.read_with(&h.cx, |p, _| p.asking()), "asks first");
    h.cx.update(|cx| page.update(cx, |p, cx| p.discard(cx)));
    h.settle();
}

fn unsaved(h: &mut Harness, page: &Entity<SettingsView>) -> usize {
    h.cx.update(|cx| page.read(cx).unsaved_count(cx))
}

fn font_size(h: &mut Harness) -> u32 {
    h.cx.update(|cx| cx.global::<TerminalFontSize>().0)
}

fn dark(h: &mut Harness) -> bool {
    h.cx.update(|cx| Theme::global(cx).mode == ThemeMode::Dark)
}

fn hide_status_item(h: &mut Harness, name: &'static str) {
    let area = area(h);
    let entry = MenuEntry::Hide(BarItem::Status(name));
    h.cx.update(|cx| area.update(cx, |_, cx| cx.emit(AreaEvent::BarChoice(entry))));
    h.settle();
}

fn status_hidden(h: &mut Harness) -> Vec<String> {
    let area = area(h);
    area.read_with(&h.cx, |a, _| a.status_bar_hidden().to_vec())
}

fn session_bar_is_right(h: &Harness) -> bool {
    h.view.read_with(&h.cx, |v, _| {
        v.columns_for_test()
            .right
            .iter()
            .any(|c| c.panel == Panel::Sessions)
    })
}

#[test]
fn a_new_text_size_shows_in_an_open_terminal_and_discard_takes_it_back() {
    let mut h = Harness::sized("live-font", 1400.0);
    h.open_workspace();
    open_tab(&mut h);
    let page = open(&mut h);
    h.settle();
    let before = file(&h);
    let narrow = cols(&mut h);
    assert_eq!(font_size(&mut h), 14);

    edit(&mut h, &page, |p, _, cx| p.set_font_size(20, cx));
    assert_eq!(font_size(&mut h), 20);
    h.wait_for("bigger cells", |h| cols(h) < narrow);
    assert_eq!(file(&h), before, "nothing is written");

    discard(&mut h, &page);
    assert!(self::page(&h).is_none());
    assert_eq!(font_size(&mut h), 14);
    assert_eq!(file(&h), before);
    h.finish();
}

#[test]
fn every_look_setting_shows_before_save_and_behaviour_waits() {
    let mut h = Harness::sized("live-look", 1400.0);
    h.open_workspace();
    h.update(|_, cx| crate::tokens::apply_theme(ThemeChoice::System, cx));
    let page = open(&mut h);
    let before = file(&h);
    let was_dark = dark(&mut h);
    let other = if was_dark {
        ThemeChoice::Light
    } else {
        ThemeChoice::Dark
    };
    let top = h.view.read_with(&h.cx, |v, _| v.top_shown());
    assert!(top.contains(&TopItem::Diff));
    assert!(!session_bar_is_right(&h));

    edit(&mut h, &page, |p, window, cx| {
        p.set_theme(other, cx);
        p.set_status_item("model", false, cx);
        p.take_status_step(2, cx);
        p.set_panel_side(Panel::Sessions, Side::Right, cx);
        p.set_top_item(TopItem::Diff, false, cx);
        p.set_agent_command("other", window, cx);
    });
    assert_eq!(dark(&mut h), !was_dark);
    assert_eq!(status_hidden(&mut h), ["model"]);
    let area = area(&mut h);
    assert_eq!(area.read_with(&h.cx, |a, _| a.status_bar_text()), 14);
    assert!(session_bar_is_right(&h));
    let shown = h.view.read_with(&h.cx, |v, _| v.top_shown());
    assert!(!shown.contains(&TopItem::Diff), "{shown:?}");
    let command = area.read_with(&h.cx, |a, _| a.settings().expect("settings").agent_command);
    assert_eq!(command, "claude", "behaviour waits for Save");
    assert_eq!(file(&h), before, "nothing is written");

    discard(&mut h, &page);
    assert_eq!(dark(&mut h), was_dark);
    assert!(status_hidden(&mut h).is_empty());
    assert_eq!(area.read_with(&h.cx, |a, _| a.status_bar_text()), 12);
    assert!(!session_bar_is_right(&h));
    assert_eq!(h.view.read_with(&h.cx, |v, _| v.top_shown()), top);
    h.finish();
}

#[test]
fn save_keeps_the_column_open_and_quitting_drops_later_edits() {
    let mut h = Harness::sized("live-save", 1400.0);
    h.open_workspace();
    let page = open(&mut h);
    edit(&mut h, &page, |p, _, cx| p.set_font_size(20, cx));
    save(&mut h, &page);
    assert_eq!(self::page(&h).as_ref(), Some(&page), "still open");
    assert_eq!(unsaved(&mut h, &page), 0);
    assert_eq!(file(&h).terminal_font_size, 20);
    assert_eq!(font_size(&mut h), 20);

    edit(&mut h, &page, |p, _, cx| p.set_font_size(21, cx));
    assert_eq!(unsaved(&mut h, &page), 1);
    let area = area(&mut h);
    assert!(
        h.cx.update(|cx| area.update(cx, |a, cx| a.confirm_quit(cx))),
        "no question"
    );
    assert_eq!(file(&h).terminal_font_size, 20);
    h.finish();
}

#[test]
fn the_close_question_save_saves_and_closes() {
    let mut h = Harness::sized("live-close-save", 1400.0);
    h.open_workspace();
    let page = open(&mut h);
    edit(&mut h, &page, |p, _, cx| p.set_font_size(20, cx));
    close(&mut h, &page);
    save(&mut h, &page);
    assert!(self::page(&h).is_none());
    assert_eq!(file(&h).terminal_font_size, 20);
    assert_eq!(font_size(&mut h), 20);
    h.finish();
}

#[test]
fn a_status_item_hidden_in_its_menu_survives_two_saves() {
    let mut h = Harness::sized("live-status-menu", 1400.0);
    h.open_workspace();
    let page = open(&mut h);
    hide_status_item(&mut h, "spend");
    edit(&mut h, &page, |p, window, cx| {
        p.set_agent_command("other", window, cx);
    });
    save(&mut h, &page);
    let saved = file(&h);
    assert_eq!(saved.status_bar_hidden, ["spend"]);
    assert_eq!(saved.agent_command, "other");

    hide_status_item(&mut h, "model");
    edit(&mut h, &page, |p, window, cx| {
        p.set_agent_command("third", window, cx);
    });
    save(&mut h, &page);
    let saved = file(&h);
    assert_eq!(saved.status_bar_hidden.len(), 2);
    assert!(saved.status_bar_hidden.iter().any(|n| n == "model"));
    assert_eq!(saved.agent_command, "third");
    h.finish();
}

/// A writer the page is not told about.
#[test]
fn the_page_shows_after_save_what_was_written_beside_it() {
    let mut h = Harness::sized("live-untold", 1400.0);
    h.open_workspace();
    let page = open(&mut h);
    let view = h.view.clone();
    h.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.change_settings(|s| s.keep_awake = !s.keep_awake, window, cx)
        });
    });
    h.settle();
    let current = file(&h).keep_awake;
    edit(&mut h, &page, |p, window, cx| {
        p.set_agent_command("other", window, cx);
    });
    save(&mut h, &page);
    let shown = h.cx.update(|cx| page.read(cx).shown_settings(cx));
    assert_eq!(shown.keep_awake, current);
    assert_eq!(unsaved(&mut h, &page), 0);
    h.finish();
}

#[test]
fn a_question_in_a_background_tab_leaves_the_full_page_settings() {
    let mut h = Harness::sized("live-background-question", 600.0);
    h.open_workspace();
    let (_, asking) = super::files::open_text(&mut h, "notes.md", "one\n");
    h.update(|window, cx| asking.update(cx, |v, cx| v.set_text("mine\n", window, cx)));
    h.settle();
    h.cx.update(|cx| asking.update(cx, |v, cx| v.ask_close(cx)));
    super::files::open_text(&mut h, "other.md", "two\n");
    open(&mut h);
    assert!(h.view.read_with(&h.cx, |v, cx| v.settings_fills_window(cx)));
    h.finish();
}

#[test]
fn a_changed_on_disk_question_shows_over_a_full_page_settings() {
    let mut h = Harness::sized("live-changed-question", 600.0);
    h.open_workspace();
    let (path, asking) = super::files::open_text(&mut h, "notes.md", "one\n");
    h.update(|window, cx| asking.update(cx, |v, cx| v.set_text("mine\n", window, cx)));
    h.settle();
    open(&mut h);
    assert!(h.view.read_with(&h.cx, |v, cx| v.settings_fills_window(cx)));

    std::fs::write(&path, "theirs, and longer\n").expect("write");
    h.wait_for("the question", |h| {
        asking.read_with(&h.cx, |v, _| v.prompt()) == Some(Prompt::Changed)
    });
    h.settle();
    assert!(!h.view.read_with(&h.cx, |v, cx| v.settings_fills_window(cx)));
    h.finish();
}

#[test]
fn the_settings_key_moves_the_keyboard_into_the_open_column() {
    let mut h = Harness::sized("live-key", 1400.0);
    h.open_workspace();
    let page = open(&mut h);
    h.focus_app();
    assert!(!h.update(|window, cx| page.read(cx).search_is_focused(window, cx)));
    h.press(crate::SETTINGS_KEY);
    assert!(h.update(|window, cx| page.read(cx).search_is_focused(window, cx)));
    h.finish();
}

fn right_click(h: &mut Harness, position: Point<Pixels>) {
    h.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Right,
                position,
                click_count: 1,
                ..MouseDownEvent::default()
            }),
            cx,
        );
    });
    h.settle();
}

/// The menu's check line for `item`.
fn line(lines: &[MenuEntry], item: BarItem) -> MenuEntry {
    lines
        .iter()
        .find(|e| matches!(e, MenuEntry::Show { item: i, .. } if *i == item))
        .cloned()
        .expect("the item's line")
}

fn ticked(entry: &MenuEntry) -> bool {
    matches!(entry, MenuEntry::Show { shown: true, .. })
}

fn reset_and_drag(h: &mut Harness, page: &Entity<SettingsView>) {
    save(h, page);
    assert_eq!(unsaved(h, page), 0);
    let (from, to) = (centre(h, TopItem::Ghosts), centre(h, TopItem::Search));
    down(h, from);
    drag_to(h, to);
    up(h, to);
    let dragged = file(h).top_bar.order;
    assert_eq!(dragged.first().map(String::as_str), Some("ghosts"));
    assert_eq!(unsaved(h, page), 0, "the page takes the drag up");
    edit(h, page, |p, window, cx| {
        p.set_agent_command("after", window, cx);
    });
    save(h, page);
    assert_eq!(file(h).top_bar.order, dragged);
}

#[test]
fn a_drag_after_a_saved_top_bar_reset_is_kept() {
    let mut h = Harness::sized("live-reset-drag", 1400.0);
    h.open_workspace();
    let page = open(&mut h);
    edit(&mut h, &page, |p, _, cx| {
        p.move_top_item(TopItem::Diff, -1, cx);
    });
    save(&mut h, &page);
    assert!(!file(&h).top_bar.order.is_empty());
    edit(&mut h, &page, |p, window, cx| {
        p.reset("top_bar", window, cx);
    });
    reset_and_drag(&mut h, &page);
    h.finish();
}

#[test]
fn a_drag_after_saving_over_hidden_names_out_of_order_is_kept() {
    let mut h = Harness::sized("live-unordered-drag", 1400.0);
    h.open_workspace();
    let view = h.view.clone();
    h.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.change_settings(
                |s| s.top_bar.hidden = vec!["mute".into(), "diff".into()],
                window,
                cx,
            )
        });
    });
    h.settle();
    let page = open(&mut h);
    edit(&mut h, &page, |p, window, cx| {
        p.set_agent_command("other", window, cx);
    });
    reset_and_drag(&mut h, &page);
    h.finish();
}

#[test]
fn the_top_bar_menu_goes_by_what_the_preview_shows() {
    let mut h = Harness::sized("live-top-menu", 1400.0);
    h.open_workspace();
    let view = h.view.clone();
    h.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.change_settings(|s| s.top_bar.hidden = vec!["todo".into()], window, cx)
        });
    });
    h.settle();
    let page = open(&mut h);
    edit(&mut h, &page, |p, _, cx| {
        p.set_top_item(TopItem::Diff, false, cx);
        p.set_top_item(TopItem::Todo, true, cx);
    });
    let menu = h.view.read_with(&h.cx, |v, _| v.bar_menu.clone());
    let at = centre(&mut h, TopItem::Todo);
    right_click(&mut h, at);
    let lines = menu.read_with(&h.cx, |m, _| m.lines());
    assert!(!ticked(&line(&lines, BarItem::Top(TopItem::Diff))));
    assert!(ticked(&line(&lines, BarItem::Top(TopItem::Todo))));
    assert_eq!(file(&h).top_bar.hidden, ["todo"], "nothing is written");

    let hide = MenuEntry::Hide(BarItem::Top(TopItem::Todo));
    h.cx.update(|cx| menu.update(cx, |_, cx| cx.emit(hide)));
    h.settle();
    let shown = h.view.read_with(&h.cx, |v, _| v.top_shown());
    assert!(!shown.contains(&TopItem::Todo), "{shown:?}");
    assert_eq!(file(&h).top_bar.hidden, ["todo"], "Diff stays unsaved");

    let show = line(&lines, BarItem::Top(TopItem::Diff));
    h.cx.update(|cx| menu.update(cx, |_, cx| cx.emit(show)));
    h.settle();
    let shown = h.view.read_with(&h.cx, |v, _| v.top_shown());
    assert!(shown.contains(&TopItem::Diff), "{shown:?}");
    assert_eq!(file(&h).top_bar.hidden, ["todo"]);
    assert_eq!(unsaved(&mut h, &page), 0);
    h.finish();
}

#[test]
fn the_status_bar_menu_goes_by_what_the_preview_shows() {
    let mut h = Harness::sized("live-status-ticks", 1400.0);
    h.open_workspace();
    open_tab(&mut h);
    hide_status_item(&mut h, "spend");
    let page = open(&mut h);
    edit(&mut h, &page, |p, _, cx| {
        p.set_status_item("model", false, cx);
        p.set_status_item("spend", true, cx);
    });
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let menu = ticker.read_with(&h.cx, |t, _| t.bar_menu());
    let strip = ticker
        .read_with(&h.cx, |t, _| t.painted("strip"))
        .expect("the strip");
    right_click(&mut h, strip.center());
    let lines = menu.read_with(&h.cx, |m, _| m.lines());
    assert!(!ticked(&line(&lines, BarItem::Status("model"))));
    assert!(ticked(&line(&lines, BarItem::Status("spend"))));
    assert_eq!(file(&h).status_bar_hidden, ["spend"], "nothing is written");

    let hide = line(&lines, BarItem::Status("spend"));
    h.cx.update(|cx| menu.update(cx, |_, cx| cx.emit(hide)));
    h.settle();
    let hidden = status_hidden(&mut h);
    assert!(hidden.iter().any(|n| n == "spend"), "{hidden:?}");
    assert!(hidden.iter().any(|n| n == "model"), "{hidden:?}");
    assert_eq!(file(&h).status_bar_hidden, ["spend"], "model stays unsaved");
    assert_eq!(unsaved(&mut h, &page), 1);
    h.finish();
}
