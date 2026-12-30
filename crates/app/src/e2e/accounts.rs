//! The Accounts section of Settings, with a fake `claude`: adding, cancelling, failing and
//! removing.

use std::fs;
use std::path::PathBuf;

use gpui::Entity;
use kiln_core::Settings;
use kiln_core::accounts::{First, share};

use super::Harness;
use super::settings::release;
use crate::accounts_model::{COLOURS, Row};
use crate::settings_view::SettingsView;

const SIGNED_IN: &str = "a@example.com · Max plan · Signed in";

/// What `claude auth login` of the fake does. Its `auth logout` adds a line to `calls` beside it,
/// and fails while a file `fail-logout` is there or no config folder is named.
pub(super) enum SignIn {
    Succeeds,
    Fails,
    Waits,
}

fn fake_claude(h: &Harness, login: SignIn) -> PathBuf {
    let dir = std::path::absolute(h.root.join("bin")).expect("absolute");
    fs::create_dir_all(&dir).expect("bin dir");
    let (name, script) = if cfg!(windows) {
        let login = match login {
            SignIn::Succeeds => "echo in> \"%CLAUDE_CONFIG_DIR%\\signed-in\"\r\nexit /b 0",
            SignIn::Fails => "exit /b 1",
            SignIn::Waits => "ping -n 60 127.0.0.1 >nul\r\nexit /b 0",
        };
        let script = format!(
            "@echo off\r\n\
             if \"%2\"==\"status\" goto status\r\n\
             if \"%2\"==\"logout\" goto logout\r\n\
             if not \"%2\"==\"login\" exit /b 0\r\n\
             {login}\r\n\
             :status\r\n\
             if not defined CLAUDE_CONFIG_DIR goto out\r\n\
             if not exist \"%CLAUDE_CONFIG_DIR%\\signed-in\" goto out\r\n\
             echo {{\"loggedIn\":true,\"email\":\"a@example.com\",\"subscriptionType\":\"max\"}}\r\n\
             exit /b 0\r\n\
             :out\r\n\
             echo {{\"loggedIn\":false}}\r\nexit /b 1\r\n\
             :logout\r\n\
             if not defined CLAUDE_CONFIG_DIR exit /b 1\r\n\
             if exist \"%~dp0fail-logout\" exit /b 1\r\n\
             echo logout>> \"%~dp0calls\"\r\n\
             del \"%CLAUDE_CONFIG_DIR%\\signed-in\"\r\n"
        );
        ("claude.cmd", script)
    } else {
        let login = match login {
            SignIn::Succeeds => "echo in > \"$CLAUDE_CONFIG_DIR/signed-in\"",
            SignIn::Fails => "exit 1",
            SignIn::Waits => "sleep 60",
        };
        let script = format!(
            "#!/bin/sh\ncase \"$2\" in\n\
             status) if [ -f \"$CLAUDE_CONFIG_DIR/signed-in\" ]; then\n\
             echo '{{\"loggedIn\":true,\"email\":\"a@example.com\",\"subscriptionType\":\"max\"}}'\n\
             else echo '{{\"loggedIn\":false}}'; exit 1; fi ;;\n\
             logout) [ -n \"$CLAUDE_CONFIG_DIR\" ] || exit 1\n\
             [ -f \"$(dirname \"$0\")/fail-logout\" ] && exit 1\n\
             echo logout >> \"$(dirname \"$0\")/calls\"\n\
             rm \"$CLAUDE_CONFIG_DIR/signed-in\" ;;\n\
             login) {login} ;;\nesac\n"
        );
        ("claude", script)
    };
    let path = dir.join(name);
    fs::write(&path, script).expect("fake claude");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    path
}

pub(super) fn open(h: &mut Harness) -> Entity<SettingsView> {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");
    let of = page.clone();
    h.update(|window, cx| of.update(cx, |p, cx| p.open_section_of("accounts", window, cx)));
    h.settle();
    page
}

/// The Accounts section over a Workspace whose agent is the fake `claude`, with a first account
/// in the test's own folder.
pub(super) fn accounts(name: &str, login: SignIn) -> (Harness, Entity<SettingsView>) {
    let mut h = Harness::new(name);
    h.open_workspace();
    let fake = fake_claude(&h, login);
    let page = open(&mut h);
    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.set_agent_command(&format!("\"{}\"", fake.display()), window, cx);
            p.save(cx);
        });
    });
    h.settle();
    let page = open(&mut h);
    let first = First::named(h.root.join("first"));
    fs::create_dir_all(&first.dir).expect("first account");
    // The terminals too, so that no test reads or writes the user's own Claude folder.
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminals");
    h.cx.update(|cx| area.update(cx, |a, _| a.set_first_account(first.clone())));
    h.cx.update(|cx| page.update(cx, |p, _| p.set_first_account(first)));
    (h, page)
}

pub(super) fn rows(h: &mut Harness, page: &Entity<SettingsView>) -> Vec<Row> {
    h.cx.update(|cx| page.read(cx).account_rows(cx))
}

pub(super) fn add(h: &mut Harness, page: &Entity<SettingsView>) {
    h.update(|window, cx| page.update(cx, |p, cx| p.add_account(window, cx)));
    h.settle();
}

pub(super) fn saved(h: &Harness) -> Settings {
    Settings::load_from(&h.dirs).expect("settings")
}

pub(super) fn folders(h: &Harness) -> usize {
    fs::read_dir(h.dirs.data_dir().join("accounts")).map_or(0, Iterator::count)
}

#[test]
fn signing_in_leaves_the_name_empty() {
    let (mut h, page) = accounts("accounts-add", SignIn::Succeeds);
    add(&mut h, &page);
    h.wait_for("the new account", |h| {
        rows(h, &page).get(1).is_some_and(|r| r.line == SIGNED_IN)
    });
    let account = saved(&h).accounts.first().cloned().expect("an account");
    assert_eq!(account.name, "");
    assert_eq!(account.colour, "lime");
    assert_eq!(rows(&mut h, &page)[0].line, "Signed out");
    assert_eq!(h.cx.update(|cx| page.read(cx).unsaved_count(cx)), 0);

    h.cx.update(|cx| {
        page.update(cx, |p, cx| {
            p.set_account_name(&account.id, "Work", cx);
            p.set_account_colour(Some(&account.id), "pink", cx);
        });
    });
    let account = saved(&h).accounts.remove(0);
    assert_eq!(
        (account.name.as_str(), account.colour.as_str()),
        ("Work", "pink")
    );
    let in_app = h
        .view
        .read_with(&h.cx, |v, _| v.settings_for_test().accounts.clone());
    assert_eq!(in_app, [account]);
    h.screenshot_pending("settings-accounts");
    h.finish();
}

#[test]
fn the_first_account_takes_a_nickname() {
    let (mut h, page) = accounts("accounts-first-name", SignIn::Succeeds);
    press_tabs(&mut h, &page, 1);
    h.type_text("Home");
    h.settle();
    assert_eq!(saved(&h).first_account_name, "Home");
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminals");
    let name = area.read_with(&h.cx, |a, _| a.account_names()[0].name.clone());
    assert_eq!(name, "Home");
    h.finish();
}

#[test]
fn a_cancelled_sign_in_leaves_nothing_behind() {
    let (mut h, page) = accounts("accounts-cancel", SignIn::Waits);
    add(&mut h, &page);
    let waiting = rows(&mut h, &page).remove(1);
    assert!(waiting.waiting, "{waiting:?}");
    assert_eq!(waiting.line, "Waiting for the browser");
    assert_eq!(folders(&h), 1);
    h.cx.update(|cx| page.update(cx, |p, cx| p.cancel_sign_in(cx)));
    assert_eq!(rows(&mut h, &page).len(), 1);
    assert_eq!(folders(&h), 0);

    add(&mut h, &page);
    h.press("escape");
    drop(page);
    h.wait_for("closing the page to cancel", |h| folders(h) == 0);
    assert_eq!(h.screen(), super::ScreenKind::Main);
    h.finish();
}

#[test]
fn a_failed_sign_in_leaves_nothing_behind() {
    let (mut h, page) = accounts("accounts-fail", SignIn::Fails);
    add(&mut h, &page);
    h.wait_for("the failure", |h| {
        h.cx.update(|cx| page.read(cx).account_message().is_some())
    });
    assert_eq!(rows(&mut h, &page).len(), 1);
    assert_eq!(saved(&h).accounts, []);
    assert_eq!(folders(&h), 0);
    h.finish();
}

pub(super) fn press_tabs(h: &mut Harness, page: &Entity<SettingsView>, tabs: usize) {
    let of = page.clone();
    h.update(|window, cx| of.update(cx, |p, cx| p.focus_row("accounts", window, cx)));
    h.settle();
    for _ in 0..tabs {
        h.press("tab");
    }
}

/// Presses the button `tabs` steps after the section's row.
pub(super) fn press_button(h: &mut Harness, page: &Entity<SettingsView>, tabs: usize) {
    press_tabs(h, page, tabs);
    h.press("space");
    release(h, "space");
}

pub(super) fn keyboard_on_row(h: &mut Harness, page: &Entity<SettingsView>) -> bool {
    let of = page.clone();
    let mut on = false;
    h.update(|window, cx| on = of.read(cx).row_has_focus("accounts", window, cx));
    on
}

#[test]
fn a_button_that_goes_leaves_the_keyboard_on_its_row() {
    let (mut h, page) = accounts("accounts-focus", SignIn::Succeeds);
    add(&mut h, &page);
    h.wait_for("the new account", |h| {
        rows(h, &page).get(1).is_some_and(|r| r.line == SIGNED_IN)
    });
    // Each row: the name, the colours, "Sign in again", "Remove".
    let remove = 2 * (COLOURS.len() + 3);
    press_button(&mut h, &page, remove);
    assert!(rows(&mut h, &page)[1].confirming);
    assert!(keyboard_on_row(&mut h, &page), "after Remove");

    // Remove account takes the place of Remove, Keep follows it.
    press_button(&mut h, &page, remove + 1);
    assert!(!rows(&mut h, &page)[1].confirming);
    assert_eq!(rows(&mut h, &page).len(), 2);
    assert!(keyboard_on_row(&mut h, &page), "after Keep");
    h.finish();
}

#[test]
fn a_removal_that_fails_puts_the_account_and_its_folders_back() {
    let (mut h, page) = accounts("accounts-remove-fails", SignIn::Succeeds);
    add(&mut h, &page);
    h.wait_for("the new account", |h| {
        rows(h, &page).get(1).is_some_and(|r| r.line == SIGNED_IN)
    });
    let mut settings = saved(&h);
    let id = settings.accounts[0].id.clone();
    settings
        .folder_accounts
        .insert("project".into(), id.clone());
    settings.save_to(&h.dirs).expect("settings");
    // A first account inside the folder makes the delete refuse.
    let folder = h.dirs.data_dir().join("accounts").join(&id);
    let first = First::named(folder.join("first"));
    fs::create_dir_all(&first.dir).expect("first account");
    h.cx.update(|cx| page.update(cx, |p, _| p.set_first_account(first)));

    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.ask_remove_account(Some(&id), cx);
            p.remove_account(window, cx);
        });
    });
    h.wait_for("the failure", |h| {
        h.cx.update(|cx| page.read(cx).account_message().is_some())
    });
    let settings = saved(&h);
    assert_eq!(settings.accounts.len(), 1);
    assert_eq!(settings.folder_accounts.get("project"), Some(&id));
    assert!(folder.exists());
    h.finish();
}

/// A login of a folder that is not there yet must still be seen to be in the user's own.
#[test]
fn a_missing_folder_in_the_first_account_overlaps_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    assert!(share::overlap(dir.path(), &dir.path().join("not/yet")));
}

#[test]
fn removing_an_account_keeps_the_first_accounts_files() {
    let (mut h, page) = accounts("accounts-remove", SignIn::Succeeds);
    let first = h.root.join("first");
    let skill = first.join("skills/review/SKILL.md");
    fs::create_dir_all(skill.parent().expect("a folder")).expect("skills");
    fs::write(&skill, "review").expect("skill");
    fs::write(first.join("CLAUDE.md"), "rules").expect("memory");
    add(&mut h, &page);
    h.wait_for("the new account", |h| {
        rows(h, &page).get(1).is_some_and(|r| r.line == SIGNED_IN)
    });
    let id = saved(&h).accounts[0].id.clone();
    let folder = h.dirs.data_dir().join("accounts").join(&id);
    share::share(&First::named(first.clone()), &folder).expect("share");
    assert!(folder.join("skills/review/SKILL.md").exists());

    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.ask_remove_account(Some(&id), cx);
            assert!(p.account_rows(cx)[1].confirming);
            p.remove_account(window, cx);
        });
    });
    h.wait_for("the folder to go", |_| !folder.exists());
    assert_eq!(rows(&mut h, &page).len(), 1);
    assert_eq!(saved(&h).accounts, []);
    assert_eq!(fs::read_to_string(&skill).expect("skill"), "review");
    assert_eq!(
        fs::read_to_string(first.join("CLAUDE.md")).expect("memory"),
        "rules"
    );
    h.cx.update(|cx| page.update(cx, |p, cx| p.save(cx)));
    h.settle();
    assert_eq!(saved(&h).accounts, [], "Save does not bring it back");
    h.finish();
}
