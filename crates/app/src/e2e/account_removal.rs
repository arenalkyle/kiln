//! Removing the first account and bringing it back, and starting with no account.

use std::fs;

use gpui::Entity;
use kiln_core::session::Binding;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::accounts::{
    SignIn, accounts, add, folders, keyboard_on_row, open, press_button, press_tabs, rows, saved,
};
use super::restore::{a_run_with_claude_and_a_shell, restart};
use super::sessions::click;
use super::settings::release;
use crate::accounts_model::{COLOURS, FIRST_REMOVAL_TEXT};
use crate::session_bar::{Launch, SessionBar};
use crate::settings_view::SettingsView;
use crate::terminal_area::TerminalArea;

pub(super) fn sign_in_first(h: &Harness) {
    fs::write(h.root.join("first").join("signed-in"), "in").expect("signed in");
}

/// How often the fake `claude` was told to sign out.
pub(super) fn sign_outs(h: &Harness) -> usize {
    let calls = fs::read_to_string(h.root.join("bin").join("calls"));
    calls.map_or(0, |c| c.lines().count())
}

pub(super) fn area(h: &Harness) -> Entity<TerminalArea> {
    h.view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminals")
}

pub(super) fn terminals(h: &Harness) -> usize {
    area(h).read_with(&h.cx, |a, _| a.windows().terminal_ids().len())
}

pub(super) fn page(h: &Harness) -> Entity<SettingsView> {
    h.view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view")
}

pub(super) fn forget(h: &mut Harness, page: &Entity<SettingsView>) {
    h.cx.update(|cx| page.update(cx, |p, cx| p.forget_first_account(cx)));
    h.settle();
}

pub(super) fn remove(h: &mut Harness, page: &Entity<SettingsView>, id: Option<&str>) {
    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.ask_remove_account(id, cx);
            p.remove_account(window, cx);
        });
    });
}

pub(super) fn bring_back(h: &mut Harness, page: &Entity<SettingsView>) {
    h.update(|window, cx| page.update(cx, |p, cx| p.add_first_account(window, cx)));
}

pub(super) fn start(h: &mut Harness) {
    let area = area(h);
    h.update(|_, cx| {
        area.update(cx, |a, cx| {
            a.start_session(MAIN_WINDOW, Binding::Scratch, cx)
                .expect("asked for");
        });
    });
    h.settle();
}

#[test]
fn a_signed_in_first_account_is_coloured_and_removed_by_signing_out() {
    let (mut h, page) = accounts("removal-sign-out", SignIn::Succeeds);
    sign_in_first(&h);
    fs::write(h.root.join("first").join("CLAUDE.md"), "rules").expect("memory");
    h.wait_for("the sign-in to show", |h| {
        rows(h, &page)[0].line.ends_with("Signed in")
    });
    let row = rows(&mut h, &page).remove(0);
    assert!(row.can_sign_in && row.can_remove, "{row:?}");
    h.cx.update(|cx| page.update(cx, |p, cx| p.set_account_colour(None, "pink", cx)));
    assert_eq!(saved(&h).first_account_colour, "pink");
    assert_eq!(rows(&mut h, &page)[0].colour, "pink");

    remove(&mut h, &page, None);
    h.wait_for("the row to go", |h| {
        rows(h, &page).is_empty() && !area(h).read_with(&h.cx, |a, _| a.signing_out_first())
    });
    assert!(saved(&h).first_account_removed);
    assert_eq!(sign_outs(&h), 1);
    let memory = fs::read_to_string(h.root.join("first").join("CLAUDE.md"));
    assert_eq!(memory.expect("memory"), "rules");
    h.finish();
}

#[test]
fn a_sign_out_that_fails_keeps_the_row_and_says_why() {
    let (mut h, page) = accounts("removal-fails", SignIn::Succeeds);
    sign_in_first(&h);
    fs::write(h.root.join("bin").join("fail-logout"), "").expect("flag");
    remove(&mut h, &page, None);
    h.wait_for("the failure", |h| {
        h.cx.update(|cx| page.read(cx).account_message().is_some())
    });
    assert_eq!(rows(&mut h, &page).len(), 1);
    assert!(!saved(&h).first_account_removed);
    h.finish();
}

#[test]
fn the_question_names_what_is_lost_and_can_only_take_it_off_the_list() {
    let (mut h, page) = accounts("removal-forget", SignIn::Succeeds);
    sign_in_first(&h);
    for lost in ["terminals outside", "MCP logins", "plugin secrets", "setup"] {
        assert!(FIRST_REMOVAL_TEXT.contains(lost), "{lost}");
    }
    h.cx.update(|cx| page.update(cx, |p, cx| p.ask_remove_account(None, cx)));
    assert!(rows(&mut h, &page)[0].confirming);
    h.cx.update(|cx| page.update(cx, |p, cx| p.keep_account(cx)));
    assert!(!rows(&mut h, &page)[0].confirming);
    assert!(!saved(&h).first_account_removed);

    forget(&mut h, &page);
    assert!(rows(&mut h, &page).is_empty());
    assert!(saved(&h).first_account_removed);
    assert_eq!(sign_outs(&h), 0);
    h.finish();
}

#[test]
fn remove_is_off_while_a_ghost_is_on_the_account() {
    let (mut h, page) = accounts("removal-ghost", SignIn::Succeeds);
    let view = crate::ghosts_model::Snapshot {
        accounts: [None].into(),
        ..Default::default()
    };
    let area = area(&h);
    h.update(|_, cx| area.update(cx, |a, cx| a.set_ghosts(view, cx)));
    let row = rows(&mut h, &page).remove(0);
    assert!(row.in_use && !row.can_remove, "{row:?}");
    forget(&mut h, &page);
    assert!(!saved(&h).first_account_removed);
    h.finish();
}

#[test]
fn the_first_account_comes_back_as_it_was_and_signs_in_only_when_signed_out() {
    let (mut h, page) = accounts("removal-back", SignIn::Fails);
    sign_in_first(&h);
    h.cx.update(|cx| {
        page.update(cx, |p, cx| p.set_account_colour(None, "pink", cx));
    });
    forget(&mut h, &page);
    // The fake's sign-in fails, so coming back proves that none was asked for.
    bring_back(&mut h, &page);
    h.wait_for("the row to come back", |h| {
        !saved(h).first_account_removed && !rows(h, &page).is_empty()
    });
    assert_eq!(rows(&mut h, &page)[0].colour, "pink");

    remove(&mut h, &page, None);
    h.wait_for("the row to go", |h| {
        rows(h, &page).is_empty() && !area(h).read_with(&h.cx, |a, _| a.signing_out_first())
    });
    bring_back(&mut h, &page);
    h.wait_for("the failure", |h| {
        h.cx.update(|cx| page.read(cx).account_message().is_some())
    });
    assert!(saved(&h).first_account_removed);
    assert!(rows(&mut h, &page).is_empty());
    h.finish();
}

#[test]
fn with_no_account_a_start_asks_for_one_and_starts_once_it_is_there() {
    super::sessions::hook_beside_this_test();
    let (mut h, page) = accounts("removal-start", SignIn::Succeeds);
    sign_in_first(&h);
    forget(&mut h, &page);
    h.press("escape");
    let before = terminals(&h);

    start(&mut h);
    assert_eq!(h.screen(), super::ScreenKind::Settings);
    let asked = self::page(&h);
    h.cx.update(|cx| asked.update(cx, |p, cx| p.cancel_add(cx)));
    h.settle();
    h.press("escape");
    assert_eq!(terminals(&h), before, "cancelled");
    assert!(saved(&h).first_account_removed);

    start(&mut h);
    let asked = self::page(&h);
    let first = kiln_core::accounts::First::named(h.root.join("first"));
    h.cx.update(|cx| asked.update(cx, |p, _| p.set_first_account(first)));
    bring_back(&mut h, &asked);
    h.wait_for("the one Session", |h| terminals(h) == before + 1);
    assert_eq!(h.screen(), super::ScreenKind::Main);
    h.settle();
    assert_eq!(terminals(&h), before + 1);
    h.finish();
}

/// Pins a folder for the start box to offer.
fn pin_project(h: &mut Harness) -> Entity<SessionBar> {
    let project = h.root.join("projects").join("app");
    fs::create_dir_all(&project).expect("a folder");
    let change = kiln_core::recent_folders::FolderChange::Pin {
        folder: project,
        pinned: true,
    };
    let area = area(h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.change_folders(change, cx)));
    h.view
        .read_with(&h.cx, |v, _| v.session_bar().cloned())
        .expect("Session bar")
}

fn open_box(h: &mut Harness, bar: &Entity<SessionBar>) {
    h.update(|window, cx| bar.update(cx, |b, cx| b.open_box(Launch::Claude, window, cx)));
    h.settle();
}

#[test]
fn the_start_box_keeps_what_was_typed_when_no_account_is_added() {
    let (mut h, page) = accounts("removal-box", SignIn::Succeeds);
    forget(&mut h, &page);
    h.press("escape");
    let bar = pin_project(&mut h);
    open_box(&mut h, &bar);
    h.type_text("app");
    h.settle();
    h.press("enter");
    release(&mut h, "enter");
    h.settle();
    assert_eq!(h.screen(), super::ScreenKind::Settings);
    h.press("escape");
    open_box(&mut h, &bar);
    let start = bar.read_with(&h.cx, |b, _| b.start_box().clone());
    assert_eq!(start.read_with(&h.cx, |b, cx| b.typed(cx)), "app");
    h.finish();
}

#[test]
fn a_removed_account_serves_no_start_and_resumes_none() {
    super::sessions::hook_beside_this_test();
    let (mut h, page) = accounts("removal-resume", SignIn::Succeeds);
    let mut settings = saved(&h);
    settings.accounts = vec![kiln_core::settings::Account {
        id: "work".into(),
        ..Default::default()
    }];
    settings.first_account_removed = true;
    settings.save_to(&h.dirs).expect("settings");
    h.press("escape");
    drop(page);
    let area = area(&h);
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    h.cx.update(|cx| area.update(cx, |a, _| a.set_context(ws, settings)));
    h.cx.update(|cx| {
        let a = area.read(cx);
        assert!(
            !a.account_needed(false),
            "another account serves new starts"
        );
        assert!(a.account_needed(true), "a conversation of the first one");
    });
    let again = open(&mut h);
    assert_eq!(rows(&mut h, &again).len(), 1);
    h.finish();
}

#[test]
fn resuming_a_conversation_of_the_removed_account_asks_first() {
    super::sessions::hook_beside_this_test();
    let (mut h, page) = accounts("removal-chat", SignIn::Succeeds);
    h.press("escape");
    drop(page);
    start(&mut h);
    let area = area(&h);
    h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| !a.sessions().is_empty())
    });
    let session = area.read_with(&h.cx, |a, _| a.sessions()[0].id.to_string());
    // As the hooks would: the conversation the Session is on.
    let line = serde_json::json!({
        "v": 1, "ts": "2026-01-01T10:00:00Z", "session": session,
        "payload": { "hook_event_name": "Stop", "session_id": "c1" },
    });
    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    let text = fs::read_to_string(&log).expect("event log");
    fs::write(&log, format!("{text}{line}\n")).expect("event log");
    let terminal = area.read_with(&h.cx, |a, _| {
        *a.windows().terminal_ids().last().expect("one")
    });
    h.cx.update(|cx| area.update(cx, |a, cx| a.close_tab(terminal, cx)));
    h.wait_for("the Session to end", |h| {
        area.read_with(&h.cx, |a, _| {
            a.sessions()[0].state == kiln_core::session::SessionState::Ended
        })
    });
    let asked = open(&mut h);
    forget(&mut h, &asked);
    h.press("escape");
    let before = terminals(&h);
    h.update(|_, cx| {
        area.update(cx, |a, cx| {
            a.chat_session(MAIN_WINDOW, Some(&session), cx);
        });
    });
    h.wait_for("the question", |h| {
        h.screen() == super::ScreenKind::Settings
    });
    assert_eq!(terminals(&h), before);
    h.finish();
}

#[test]
fn with_the_first_account_removed_the_start_box_shows_the_one_that_serves() {
    let (mut h, page) = accounts("removal-serving", SignIn::Succeeds);
    add(&mut h, &page);
    h.wait_for("the new account", |h| saved(h).accounts.len() == 1);
    let id = saved(&h).accounts[0].id.clone();
    h.cx.update(|cx| page.update(cx, |p, cx| p.set_account_name(&id, "Work", cx)));
    forget(&mut h, &page);
    h.press("escape");

    let bar = pin_project(&mut h);
    open_box(&mut h, &bar);
    let start = bar.read_with(&h.cx, |b, _| b.start_box().clone());
    h.wait_for("its sign-in", |h| {
        start.read_with(&h.cx, |b, cx| b.signed_in(cx))
    });
    assert_eq!(start.read_with(&h.cx, |b, cx| b.account(cx)), Some(id));
    let offered = start.read_with(&h.cx, |b, cx| b.offered(cx));
    let names: Vec<_> = offered.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["Work"]);
    h.finish();
}

#[test]
fn only_a_removed_first_account_is_asked_about_and_a_new_one_gets_its_own_folder() {
    let (mut h, page) = accounts("removal-new", SignIn::Succeeds);
    sign_in_first(&h);
    h.wait_for("the sign-in to show", |h| {
        rows(h, &page)[0].line.ends_with("Signed in")
    });
    // A row: the name, the colours, "Sign in again", "Remove"; then "+ Add account".
    let row = COLOURS.len() + 3;

    // With the first account listed, the button adds at once.
    press_button(&mut h, &page, row + 1);
    h.wait_for("the further account", |h| saved(h).accounts.len() == 1);
    assert_eq!(folders(&h), 1);

    forget(&mut h, &page);
    press_button(&mut h, &page, row + 1);
    assert_eq!(folders(&h), 1, "asked first");
    // "Main account", "New account", "Cancel".
    press_button(&mut h, &page, row + 2);
    h.wait_for("the new account", |h| saved(h).accounts.len() == 2);
    assert_eq!(folders(&h), 2);
    assert!(saved(&h).first_account_removed);
    h.finish();
}

#[test]
fn with_no_account_the_add_button_is_the_only_one() {
    let (mut h, page) = accounts("removal-only-button", SignIn::Succeeds);
    forget(&mut h, &page);
    assert!(rows(&mut h, &page).is_empty());
    press_tabs(&mut h, &page, 1);
    assert!(keyboard_on_row(&mut h, &page), "the button");
    press_tabs(&mut h, &page, 2);
    assert!(!keyboard_on_row(&mut h, &page), "nothing after it");
    h.finish();
}

#[test]
fn a_failed_sign_in_starts_nothing_and_keeps_the_text() {
    super::sessions::hook_beside_this_test();
    let (mut h, page) = accounts("removal-start-fails", SignIn::Fails);
    forget(&mut h, &page);
    h.press("escape");
    let before = terminals(&h);
    let bar = pin_project(&mut h);
    let first = kiln_core::accounts::First::named(h.root.join("first"));
    let ask = |h: &mut Harness| {
        open_box(h, &bar);
        // The box keeps the text of the last try.
        let start = bar.read_with(&h.cx, |b, _| b.start_box().clone());
        if start.read_with(&h.cx, |b, cx| b.typed(cx)).is_empty() {
            h.type_text("app");
            h.settle();
        }
        h.press("enter");
        release(h, "enter");
        h.settle();
        assert_eq!(h.screen(), super::ScreenKind::Settings);
        let asked = self::page(h);
        h.cx.update(|cx| asked.update(cx, |p, _| p.set_first_account(first.clone())));
        asked
    };
    let failed = |h: &mut Harness, asked: &Entity<SettingsView>| {
        h.wait_for("the failure", |h| {
            h.cx.update(|cx| asked.read(cx).account_message().is_some())
        });
        h.settle();
        assert_eq!(terminals(h), before);
        assert_eq!(folders(h), 0);
        assert!(saved(h).first_account_removed);
        h.press("escape");
    };

    let asked = ask(&mut h);
    bring_back(&mut h, &asked);
    failed(&mut h, &asked);
    open_box(&mut h, &bar);
    let start = bar.read_with(&h.cx, |b, _| b.start_box().clone());
    assert_eq!(start.read_with(&h.cx, |b, cx| b.typed(cx)), "app");
    h.press("escape");

    let asked = ask(&mut h);
    add(&mut h, &asked);
    failed(&mut h, &asked);

    // What waited is gone: an account added later starts nothing.
    sign_in_first(&h);
    let later = open(&mut h);
    h.cx.update(|cx| later.update(cx, |p, _| p.set_first_account(first.clone())));
    bring_back(&mut h, &later);
    h.wait_for("the row to come back", |h| !saved(h).first_account_removed);
    h.settle();
    assert_eq!(terminals(&h), before);
    h.finish();
}

#[test]
fn a_restore_that_resumes_the_removed_account_waits_for_it() {
    let mut h = Harness::new("removal-restore");
    let (ws, _) = a_run_with_claude_and_a_shell(&mut h);
    let mut settings = saved(&h);
    settings.first_account_removed = true;
    settings.save_to(&h.dirs).expect("settings");
    restart(&mut h, ws.clone());
    let area = area(&h);
    h.wait_for("the offer", |h| {
        area.read_with(&h.cx, |a, _| a.restore_offer().is_some())
    });
    let restore = |h: &mut Harness| {
        h.cx.update(|cx| area.update(cx, |a, cx| a.restore_run(&[0, 1].into(), cx)));
        h.wait_for("the question", |h| {
            h.screen() == super::ScreenKind::Settings
        });
        assert_eq!(terminals(h), 0);
        area.read_with(&h.cx, |a, _| {
            assert!(a.restore_offer().is_some() && a.restore_progress().is_none());
        });
    };

    restore(&mut h);
    let asked = self::page(&h);
    h.cx.update(|cx| asked.update(cx, |p, cx| p.cancel_add(cx)));
    h.settle();
    assert_eq!(terminals(&h), 0, "cancelled");
    h.press("escape");

    restore(&mut h);
    // As the step does once the account is back.
    settings.first_account_removed = false;
    h.cx.update(|cx| area.update(cx, |a, _| a.set_context(ws.clone(), settings.clone())));
    h.cx.update(|cx| area.update(cx, |a, cx| assert!(a.account_step_ended(cx))));
    h.wait_for("both terminals", |h| terminals(h) == 2);
    h.finish();
}

#[test]
fn opening_a_ghost_of_the_removed_account_waits_for_it() {
    super::sessions::hook_beside_this_test();
    let (mut h, page) = accounts("removal-ghost-open", SignIn::Succeeds);
    sign_in_first(&h);
    forget(&mut h, &page);
    h.press("escape");
    let worktree = std::path::absolute(h.root.join("tree")).expect("absolute");
    fs::create_dir_all(&worktree).expect("worktree");
    let runs = serde_json::json!({ "v": 2, "runs": [{
        "ticket": "kiln-1", "todo": "build", "conversation": "c1", "worktree": worktree,
    }] });
    let file = h.dirs.usage_file().with_file_name("ghosts.json");
    fs::create_dir_all(file.parent().expect("a parent")).expect("folder");
    fs::write(file, runs.to_string()).expect("runs");
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    let area = area(&h);
    let before = terminals(&h);

    h.cx.update(|cx| area.update(cx, |a, cx| a.open_ghost(MAIN_WINDOW, "kiln-1", cx)));
    h.wait_for("the question", |h| {
        h.screen() == super::ScreenKind::Settings
    });
    assert_eq!(terminals(&h), before);
    h.wait_for("the Ghost to be given back", |h| {
        let held = kiln_core::ghost::take::taken(&h.dirs, &ws);
        held.expect("holds").is_empty()
    });

    let asked = self::page(&h);
    let first = kiln_core::accounts::First::named(h.root.join("first"));
    h.cx.update(|cx| asked.update(cx, |p, _| p.set_first_account(first)));
    bring_back(&mut h, &asked);
    h.wait_for("the Ghost's Session", |h| terminals(h) == before + 1);
    h.finish();
}

#[test]
fn a_click_on_sign_in_again_signs_the_first_account_in() {
    let (mut h, page) = accounts("removal-sign-in-click", SignIn::Waits);
    sign_in_first(&h);
    h.wait_for("the sign-in to show", |h| {
        rows(h, &page)[0].line.ends_with("Signed in")
    });
    h.settle();
    let button = page.read_with(&h.cx, |p, _| p.first_sign_in_bounds());
    assert!(button.size.width > gpui::px(0.0), "drawn");
    click(&mut h, button.center());
    let row = rows(&mut h, &page).remove(0);
    assert!(row.waiting, "{row:?}");
    h.cx.update(|cx| page.update(cx, |p, cx| p.cancel_sign_in(cx)));
    h.finish();
}
