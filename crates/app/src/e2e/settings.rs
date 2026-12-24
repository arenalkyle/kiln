//! The Settings page: search, unsaved changes, the footer, errors and the keyboard.

use gpui::{AppContext as _, Entity, KeyUpEvent, Keystroke, PlatformInput, px, size};
use kiln_core::Settings;

use super::{Harness, ScreenKind};
use crate::settings_view::SettingsView;

const SAVE_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-s"
} else {
    "ctrl-s"
};

/// Resizes the window the way the platform does.
pub(super) fn resize(h: &mut Harness, width: f32, height: f32) {
    let to = size(px(width), px(height));
    h.update(|window, cx| {
        window.resize(to);
        window.bounds_changed(cx);
    });
    h.settle();
    h.update(|window, _| {
        assert_eq!(window.viewport_size(), to);
        window.refresh();
    });
    h.settle();
}

/// The key coming up, which is when a focused control is pressed.
fn release(h: &mut Harness, key: &'static str) {
    let keystroke = Keystroke::parse(key).expect("keystroke");
    h.update(|window, cx| {
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    });
    h.settle();
}

fn open(h: &mut Harness) -> Entity<SettingsView> {
    h.focus_app();
    h.press(crate::SETTINGS_KEY);
    page(h)
}

fn page(h: &mut Harness) -> Entity<SettingsView> {
    h.view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view")
}

fn listed(h: &mut Harness, page: &Entity<SettingsView>) -> Vec<&'static str> {
    h.cx.update(|cx| page.read(cx).listed_keys(cx))
}

fn unsaved(h: &mut Harness, page: &Entity<SettingsView>) -> usize {
    h.cx.update(|cx| page.read(cx).unsaved_count(cx))
}

#[test]
fn search_finds_by_name_description_and_key() {
    let mut h = Harness::new("settings-search");
    h.open_workspace();
    let page = open(&mut h);
    assert!(listed(&mut h, &page).contains(&"workspace_path"));
    assert!(!listed(&mut h, &page).contains(&"sounds"));

    for (typed, key) in [
        ("review timeout", "review_timeout_secs"),
        ("classic renderer", "claude_scrollback"),
        ("idle_alert", "idle_alert_minutes"),
    ] {
        h.type_text(typed);
        assert_eq!(listed(&mut h, &page), [key], "{typed}");
        h.press("escape");
        assert_eq!(h.screen(), ScreenKind::Settings, "the first Esc clears");
        assert!(listed(&mut h, &page).contains(&"workspace_path"));
    }

    h.press("escape");
    assert_eq!(h.screen(), ScreenKind::Main);
    h.finish();
}

#[test]
fn a_value_put_back_is_no_longer_unsaved() {
    let mut h = Harness::new("settings-unsaved");
    h.open_workspace();
    let page = open(&mut h);
    assert_eq!(unsaved(&mut h, &page), 0);

    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.set_tickets_enabled(true, cx);
            p.set_agent_command("other", window, cx);
            p.set_idle_minutes("many", window, cx);
            p.add_row("", "", window, cx);
        });
    });
    assert_eq!(unsaved(&mut h, &page), 3, "a blank prefix row is no change");

    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.set_tickets_enabled(false, cx);
            p.set_agent_command("claude", window, cx);
            p.set_idle_minutes("50", window, cx);
        });
    });
    assert_eq!(unsaved(&mut h, &page), 0);

    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.set_agent_command("other", window, cx);
            p.reset("agent_command", window, cx);
        });
    });
    assert_eq!(unsaved(&mut h, &page), 0, "Reset to default");
    h.finish();
}

#[test]
fn close_asks_in_the_footer_while_something_is_unsaved() {
    let mut h = Harness::new("settings-close");
    h.open_workspace();
    let page = open(&mut h);
    h.cx.update(|cx| page.update(cx, |p, cx| p.set_tickets_enabled(true, cx)));
    h.press("escape");
    assert_eq!(h.screen(), ScreenKind::Settings);
    assert!(page.read_with(&h.cx, |p, _| p.asking()));
    h.press("escape");
    assert!(!page.read_with(&h.cx, |p, _| p.asking()), "keep editing");
    h.press(SAVE_KEY);
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    assert!(
        Settings::load_from(&h.dirs)
            .expect("settings")
            .tickets_enabled
    );
    h.finish();
}

#[test]
fn the_footer_stays_on_screen_in_a_small_window() {
    let mut h = Harness::new("settings-small");
    h.open_workspace();
    let page = open(&mut h);
    resize(&mut h, 480.0, 320.0);
    let small = size(px(480.0), px(320.0));
    let footer = page.read_with(&h.cx, |p, _| p.footer_bounds());
    assert!(footer.size.height > px(0.0));
    assert!(footer.bottom() <= small.height, "{footer:?}");
    assert!(footer.right() <= small.width, "{footer:?}");
    h.finish();
}

#[test]
fn an_error_opens_its_section_and_scrolls_to_it() {
    let mut h = Harness::new("settings-error");
    h.open_workspace();
    let page = open(&mut h);
    resize(&mut h, 1000.0, 320.0);
    assert!(!listed(&mut h, &page).contains(&"idle_alert_minutes"));
    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.set_idle_minutes("many", window, cx);
            p.save(cx);
        });
    });
    h.settle();
    h.update(|window, _| window.refresh());
    h.settle();
    assert_eq!(h.screen(), ScreenKind::Settings);
    assert!(listed(&mut h, &page).contains(&"idle_alert_minutes"));
    let message = page.read_with(&h.cx, |p, _| p.footer_error());
    assert!(
        message
            .expect("an error")
            .starts_with("Idle alert (minutes): "),
    );
    assert!(page.read_with(&h.cx, |p, _| p.is_in_view("idle_alert_minutes")));
    h.finish();
}

#[test]
fn a_setting_is_found_changed_and_saved_with_the_keyboard_alone() {
    let mut h = Harness::new("settings-keyboard");
    h.open_workspace();
    open(&mut h);
    h.type_text("tickets_enabled");
    for _ in 0..7 {
        h.press("tab");
    }
    h.press("space");
    release(&mut h, "space");
    h.press(SAVE_KEY);
    h.wait_for("the main screen", |h| h.screen() == ScreenKind::Main);
    assert!(
        Settings::load_from(&h.dirs)
            .expect("settings")
            .tickets_enabled
    );
    h.finish();
}

#[test]
fn a_refused_value_of_the_file_is_named_on_the_page() {
    let mut h = Harness::new("settings-refused");
    let path = h.dirs.settings_file();
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(&path, "theme = 5\n").expect("write");
    let settings = Settings::load_from(&h.dirs).expect("settings");
    let dirs = h.dirs.clone();
    let page = h.update(|window, cx| {
        cx.new(|cx| SettingsView::new(dirs, settings, "kiln".to_string(), window, cx))
    });
    let notice = page.read_with(&h.cx, |p, _| p.refused_notice());
    assert!(notice.expect("a notice").ends_with("theme"));
    h.finish();
}
