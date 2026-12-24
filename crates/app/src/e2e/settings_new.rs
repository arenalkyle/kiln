//! The newer settings: theme, shell and status bar items.

use gpui_component::{Theme, ThemeMode};
use kiln_core::Settings;
use kiln_core::settings::ThemeChoice;

use super::sessions::area;
use super::{Harness, ScreenKind};

const SAVE_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-s"
} else {
    "ctrl-s"
};

fn mode(h: &mut Harness) -> ThemeMode {
    h.cx.update(|cx| Theme::global(cx).mode)
}

#[test]
fn theme_shell_and_status_items_apply_on_save() {
    let mut h = Harness::new("settings-new");
    assert_eq!(mode(&mut h), ThemeMode::Dark, "new harness");
    h.open_workspace();
    assert_eq!(mode(&mut h), ThemeMode::Dark, "workspace opened");
    h.focus_app();
    assert_eq!(mode(&mut h), ThemeMode::Dark, "at the start");
    h.press(crate::SETTINGS_KEY);
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    assert_eq!(mode(&mut h), ThemeMode::Dark, "once opened");

    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.set_theme(ThemeChoice::Light, cx);
            p.set_status_item("context", false, cx);
            p.set_status_item("tokens", false, cx);
            p.set_shell("no-such-shell-here", window, cx);
        });
    });
    h.settle();
    h.press("escape");
    assert!(h.cx.update(|cx| page.read(cx).asking()));
    assert_eq!(mode(&mut h), ThemeMode::Dark, "not before Save");

    h.press(SAVE_KEY);
    assert_eq!(h.screen(), ScreenKind::Settings);
    let error = h.cx.update(|cx| page.read(cx).footer_error());
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.contains("no-such-shell")),
        "{error:?}"
    );

    h.press("escape");
    h.update(|_, cx| crate::tokens::apply_theme(ThemeChoice::Light, cx));
    h.settle();
    h.update(|window, cx| {
        page.update(cx, |p, cx| p.set_shell("\"my shell\" -i", window, cx));
    });
    let missing = crate::terminal_area::missing_shell("\"my shell\" -i");
    assert!(missing.is_some(), "a quoted name is one program");
    h.update(|window, cx| page.update(cx, |p, cx| p.set_shell("", window, cx)));
    h.press(SAVE_KEY);
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);

    assert_eq!(mode(&mut h), ThemeMode::Light);
    let saved = Settings::load_from(&h.dirs).expect("settings");
    assert_eq!(saved.theme, ThemeChoice::Light);
    assert_eq!(saved.status_bar_hidden, ["tokens", "context"]);
    let area = area(&mut h);
    let hidden = h.cx.update(|cx| area.read(cx).status_bar_hidden().to_vec());
    assert_eq!(hidden, ["tokens", "context"]);
    h.finish();
}

#[test]
fn an_open_question_survives_a_theme_change() {
    let mut h = Harness::new("settings-theme-question");
    h.open_workspace();
    h.focus_app();
    h.press(crate::SETTINGS_KEY);
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.update(|_, cx| page.update(cx, |p, cx| p.set_keep_awake(false, cx)));
    h.press("escape");
    assert!(h.cx.update(|cx| page.read(cx).asking()));
    for (choice, want) in [
        (ThemeChoice::Light, ThemeMode::Light),
        (ThemeChoice::Dark, ThemeMode::Dark),
    ] {
        h.update(|_, cx| crate::tokens::apply_theme(choice, cx));
        h.settle();
        assert_eq!(mode(&mut h), want);
        assert!(h.cx.update(|cx| page.read(cx).asking()));
    }
    h.finish();
}

#[test]
fn a_chosen_shell_is_the_shell_of_new_terminals() {
    let mut h = Harness::new("settings-shell");
    h.open_workspace();
    h.focus_app();
    h.press(crate::SETTINGS_KEY);
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    let name = if cfg!(windows) { "cmd" } else { "sh" };
    h.update(|window, cx| page.update(cx, |p, cx| p.set_shell(name, window, cx)));
    h.press(SAVE_KEY);
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    let area = area(&mut h);
    let spec = h.cx.update(|cx| area.read(cx).default_spec());
    assert_eq!(spec.program.as_deref(), Some(name));
    assert_eq!(spec.title, name);
    h.finish();
}
