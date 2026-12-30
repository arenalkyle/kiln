//! Changing keys on the Settings page.

use kiln_core::Settings;

use super::*;

#[test]
fn keys_are_taken_refused_swapped_and_saved() {
    let mut h = Harness::new("shortcuts");
    h.open_workspace();
    h.focus_app();
    h.press(crate::SETTINGS_KEY);
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    h.update(|window, cx| {
        page.update(cx, |s, cx| s.open_section_of("shortcuts", window, cx));
    });
    h.settle();

    let close_tab = if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-shift-w"
    };
    h.update(|window, cx| page.update(cx, |s, cx| s.change_shortcut(0, window, cx)));
    h.settle();
    h.press("ctrl-c");
    h.press(close_tab);
    assert_eq!(h.screen(), ScreenKind::Settings);
    h.update(|_, cx| page.update(cx, |s, cx| s.swap_shortcuts(cx)));
    h.settle();
    h.update(|_, cx| page.update(cx, |s, cx| s.save(cx)));
    h.close_settings();
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);

    let saved = Settings::load_from(&h.dirs).expect("settings").shortcuts;
    let new_shell = saved.get("new_shell").map(String::as_str);
    assert_eq!(new_shell, Some(close_tab));
    assert_eq!(saved.len(), 2, "{saved:?}");
    h.finish();
}
