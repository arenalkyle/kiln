//! The Accounts section of Settings, with a fake `claude`: adding, cancelling, failing and
//! removing.

use std::fs;
use std::path::PathBuf;

use gpui::Entity;
use kiln_core::Settings;
use kiln_core::accounts::{First, share};

use super::Harness;
use crate::accounts_model::Row;
use crate::settings_view::SettingsView;

const SIGNED_IN: &str = "a@example.com · Max plan · Signed in";

/// What `claude auth login` of the fake does.
enum SignIn {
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
             {login}\r\n\
             :status\r\n\
             if not defined CLAUDE_CONFIG_DIR goto out\r\n\
             if not exist \"%CLAUDE_CONFIG_DIR%\\signed-in\" goto out\r\n\
             echo {{\"loggedIn\":true,\"email\":\"a@example.com\",\"subscriptionType\":\"max\"}}\r\n\
             exit /b 0\r\n\
             :out\r\n\
             echo {{\"loggedIn\":false}}\r\nexit /b 1\r\n\
             :logout\r\n\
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
             logout) rm \"$CLAUDE_CONFIG_DIR/signed-in\" ;;\n\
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

fn open(h: &mut Harness) -> Entity<SettingsView> {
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
fn accounts(name: &str, login: SignIn) -> (Harness, Entity<SettingsView>) {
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
    h.cx.update(|cx| page.update(cx, |p, _| p.set_first_account(first)));
    (h, page)
}

fn rows(h: &mut Harness, page: &Entity<SettingsView>) -> Vec<Row> {
    h.cx.update(|cx| page.read(cx).account_rows(cx))
}

fn add(h: &mut Harness, page: &Entity<SettingsView>) {
    h.update(|window, cx| page.update(cx, |p, cx| p.add_account(window, cx)));
    h.settle();
}

fn saved(h: &Harness) -> Settings {
    Settings::load_from(&h.dirs).expect("settings")
}

fn folders(h: &Harness) -> usize {
    fs::read_dir(h.dirs.data_dir().join("accounts")).map_or(0, Iterator::count)
}

#[test]
fn an_added_account_is_named_by_its_email_and_written_at_once() {
    let (mut h, page) = accounts("accounts-add", SignIn::Succeeds);
    add(&mut h, &page);
    h.wait_for("the new account", |h| {
        rows(h, &page).get(1).is_some_and(|r| r.line == SIGNED_IN)
    });
    let account = saved(&h).accounts.first().cloned().expect("an account");
    assert_eq!(account.name, "a@example.com");
    assert_eq!(account.colour, "lime");
    assert_eq!(rows(&mut h, &page)[0].line, "Signed out");
    assert_eq!(h.cx.update(|cx| page.read(cx).unsaved_count(cx)), 0);

    h.cx.update(|cx| {
        page.update(cx, |p, cx| {
            p.set_account_name(&account.id, "Work", cx);
            p.set_account_colour(&account.id, "pink", cx);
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
