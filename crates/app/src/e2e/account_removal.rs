//! Removing the first account and bringing it back, and starting with no account.

use std::fs;

use gpui::Entity;
use kiln_core::session::Binding;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::accounts::{SignIn, accounts, open, rows, saved};
use super::settings::release;
use crate::accounts_model::FIRST_REMOVAL_TEXT;
use crate::session_bar::Launch;
use crate::settings_view::SettingsView;
use crate::terminal_area::TerminalArea;

fn sign_in_first(h: &Harness) {
    fs::write(h.root.join("first").join("signed-in"), "in").expect("signed in");
}

/// How often the fake `claude` was told to sign out.
fn sign_outs(h: &Harness) -> usize {
    let calls = fs::read_to_string(h.root.join("bin").join("calls"));
    calls.map_or(0, |c| c.lines().count())
}

fn area(h: &Harness) -> Entity<TerminalArea> {
    h.view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminals")
}

fn terminals(h: &Harness) -> usize {
    area(h).read_with(&h.cx, |a, _| a.windows().terminal_ids().len())
}

fn page(h: &Harness) -> Entity<SettingsView> {
    h.view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view")
}

fn forget(h: &mut Harness, page: &Entity<SettingsView>) {
    h.cx.update(|cx| page.update(cx, |p, cx| p.forget_first_account(cx)));
    h.settle();
}

fn remove(h: &mut Harness, page: &Entity<SettingsView>, id: Option<&str>) {
    h.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.ask_remove_account(id, cx);
            p.remove_account(window, cx);
        });
    });
}

fn bring_back(h: &mut Harness, page: &Entity<SettingsView>) {
    h.update(|window, cx| page.update(cx, |p, cx| p.add_first_account(window, cx)));
}

fn start(h: &mut Harness) {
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
    h.wait_for("the row to go", |h| rows(h, &page).is_empty());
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
    h.wait_for("the row to go", |h| rows(h, &page).is_empty());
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

#[test]
fn the_start_box_keeps_what_was_typed_when_no_account_is_added() {
    let (mut h, page) = accounts("removal-box", SignIn::Succeeds);
    forget(&mut h, &page);
    h.press("escape");
    let project = h.root.join("projects").join("app");
    fs::create_dir_all(&project).expect("a folder");
    let area = area(&h);
    let change = kiln_core::recent_folders::FolderChange::Pin {
        folder: project,
        pinned: true,
    };
    h.cx.update(|cx| area.update(cx, |a, cx| a.change_folders(change, cx)));
    let bar = h
        .view
        .read_with(&h.cx, |v, _| v.session_bar().cloned())
        .expect("Session bar");
    let open_box = |h: &mut Harness| {
        h.update(|window, cx| bar.update(cx, |b, cx| b.open_box(Launch::Claude, window, cx)));
        h.settle();
    };
    open_box(&mut h);
    h.type_text("app");
    h.settle();
    h.press("enter");
    release(&mut h, "enter");
    h.settle();
    assert_eq!(h.screen(), super::ScreenKind::Settings);
    h.press("escape");
    open_box(&mut h);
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
