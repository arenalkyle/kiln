//! The start box of the bar's buttons, by keyboard: one account and two, with a fake `claude`.

use std::fs;
use std::path::{Path, PathBuf};

use gpui::{Bounds, Entity, Keystroke, Pixels, PlatformInput, ScrollDelta, ScrollEvent, point, px};
use kiln_core::Settings;
use kiln_core::accounts::First;
use kiln_core::recent_folders::FolderChange;
use kiln_core::settings::Account;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use crate::session_bar::{Launch, SessionBar};
use crate::start_box::{StartBox, parts};
use crate::terminal_area::TerminalArea;

fn area(h: &Harness) -> Entity<TerminalArea> {
    h.view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area")
}

fn bar(h: &Harness) -> Entity<SessionBar> {
    h.view
        .read_with(&h.cx, |v, _| v.session_bar().cloned())
        .expect("Session bar")
}

fn open(h: &mut Harness, launch: Launch) -> Entity<StartBox> {
    let bar = bar(h);
    h.update(|window, cx| bar.update(cx, |b, cx| b.open_box(launch, window, cx)));
    h.settle();
    bar.read_with(&h.cx, |b, _| b.start_box().clone())
}

fn folder(h: &Harness, name: &str) -> PathBuf {
    let folder = h.root.join("projects").join(name);
    fs::create_dir_all(&folder).expect("a folder");
    folder
}

fn pin(h: &mut Harness, folder: &Path) {
    let area = area(h);
    let change = FolderChange::Pin {
        folder: folder.to_path_buf(),
        pinned: true,
    };
    h.cx.update(|cx| area.update(cx, |a, cx| a.change_folders(change, cx)));
    h.settle();
}

fn terminals(h: &Harness) -> usize {
    area(h).read_with(&h.cx, |a, _| a.windows().terminal_ids().len())
}

fn started_in(h: &mut Harness, folder: &Path) {
    let area = area(h);
    let folder = fs::canonicalize(folder).expect("the folder");
    h.wait_for("the terminal in the folder", |h| {
        if let Some(notice) = area.read_with(&h.cx, |a, _| a.notice().map(str::to_owned)) {
            panic!("{notice}");
        }
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW)
                .and_then(|t| a.view(t).cloned())
                .is_some()
        }) && area.read_with(&h.cx, |a, cx| {
            a.active_terminal(MAIN_WINDOW)
                .and_then(|t| a.view(t))
                .and_then(|v| v.read(cx).handle().spec().cwd.as_ref())
                .and_then(|cwd| fs::canonicalize(cwd).ok())
                == Some(folder.clone())
        })
    });
}

#[test]
fn the_box_starts_a_shell_by_keyboard_in_a_filtered_folder_with_one_account() {
    let mut h = Harness::new("start-box-keyboard");
    h.open_workspace();
    let (alpha, beta) = (folder(&h, "alpha"), folder(&h, "beta"));
    pin(&mut h, &alpha);
    pin(&mut h, &beta);

    let start = open(&mut h, Launch::Shell);
    let selected = start.read_with(&h.cx, |b, cx| b.selected_folder(cx));
    assert_eq!(selected, Some(alpha.clone()), "pinned first");
    h.press("down");
    let selected = start.read_with(&h.cx, |b, cx| b.selected_folder(cx));
    assert_eq!(selected, Some(beta.clone()));
    h.type_text("alph");
    let visible = start.read_with(&h.cx, |b, cx| b.visible(cx));
    assert_eq!(visible.len(), 1);
    h.press("enter");
    started_in(&mut h, &alpha);
    assert!(!bar(&h).read_with(&h.cx, |b, _| b.popover_open()));

    let area = area(&h);
    let mark = area.read_with(&h.cx, |a, _| {
        a.account_mark(a.active_terminal(MAIN_WINDOW).expect("a terminal"), true)
    });
    assert_eq!(mark, None, "one account shows no edge");
    h.finish();
}

/// A `claude` that says it is signed out and otherwise does nothing.
fn fake_claude(h: &Harness) -> PathBuf {
    claude_saying(h, false)
}

fn claude_saying(h: &Harness, logged_in: bool) -> PathBuf {
    let dir = std::path::absolute(h.root.join("bin")).expect("absolute");
    fs::create_dir_all(&dir).expect("bin dir");
    let status = format!("{{\"loggedIn\":{logged_in}}}");
    let (name, script) = if cfg!(windows) {
        (
            "claude.cmd",
            format!("@echo off\r\nif \"%2\"==\"status\" echo {status}\r\n"),
        )
    } else {
        (
            "claude",
            format!("#!/bin/sh\n[ \"$2\" = status ] && echo '{status}'\n"),
        )
    };
    let path = dir.join(name);
    fs::write(&path, script).expect("fake claude");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("executable");
    }
    path
}

#[test]
fn the_shortcut_opens_the_box_for_claude_and_starts_nothing() {
    let mut h = Harness::new("start-box-shortcut");
    h.open_workspace();
    let fake = fake_claude(&h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let area = area(&h);
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_context(ws, settings);
            a.set_cwd(cwd);
            a.new_tab(MAIN_WINDOW, cx);
        });
    });
    h.settle();
    let before = terminals(&h);
    assert_eq!(before, 1);

    h.press(if cfg!(target_os = "macos") {
        "cmd-shift-k"
    } else {
        "ctrl-shift-k"
    });
    let bar = bar(&h);
    assert!(bar.read_with(&h.cx, |b, _| b.popover_open()));
    let start = bar.read_with(&h.cx, |b, _| b.start_box().clone());
    assert_eq!(start.read_with(&h.cx, |b, _| b.launch()), Launch::Claude);
    let read = start.clone();
    assert!(h.update(|window, cx| read.read(cx).has_focus(window, cx)));
    assert_eq!(terminals(&h), before);
    h.finish();
}

#[test]
fn the_box_takes_the_account_of_the_folder_above_and_a_second_press_is_ignored() {
    let mut h = Harness::new("start-box-accounts");
    h.open_workspace();
    let project = folder(&h, "work/app");
    super::sessions::hook_beside_this_test();
    let fake = claude_saying(&h, true);
    let first = h.root.join("first");
    fs::create_dir_all(&first).expect("the first account");
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        accounts: vec![Account {
            id: "work".into(),
            name: "Work".into(),
            colour: "teal".into(),
            ..Account::default()
        }],
        pinned_folders: vec![project.clone()],
        folder_accounts: [(
            h.root.join("projects").join("work").display().to_string(),
            "work".to_owned(),
        )]
        .into(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let area = area(&h);
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            a.set_context(ws, settings);
            a.set_first_account(First {
                json: first.join(".claude.json"),
                dir: first,
            });
        });
    });

    let start = open(&mut h, Launch::Claude);
    let account = start.read_with(&h.cx, |b, cx| b.account(cx));
    assert_eq!(account.as_deref(), Some("work"));
    // A path that matches no row takes the account of the folder above it, too.
    let typed = folder(&h, "work/typed");
    h.type_text(&typed.display().to_string());
    assert_eq!(start.read_with(&h.cx, |b, cx| b.visible(cx)), []);
    let account = start.read_with(&h.cx, |b, cx| b.account(cx));
    assert_eq!(account.as_deref(), Some("work"));
    h.wait_for("the login to be read", |h| {
        start.read_with(&h.cx, |b, cx| b.signed_in(cx))
    });
    h.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").expect("a key"), cx);
    });
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.start(MAIN_WINDOW, Launch::Claude, None, cx));
    });
    started_in(&mut h, &typed);
    h.wait_for("starting to be over", |h| {
        area.read_with(&h.cx, |a, _| a.starting() == 0)
    });
    assert_eq!(terminals(&h), 1, "the second press started another");
    let mark = area.read_with(&h.cx, |a, _| {
        a.account_mark(a.active_terminal(MAIN_WINDOW).expect("a terminal"), true)
    });
    let (colour, name) = mark.expect("an account mark");
    assert!(colour.is_some());
    assert_eq!(name, "Work");
    h.finish();
}

fn box_with(
    name: &str,
    width: f32,
    launch: Launch,
    further: &[&str],
    folders: usize,
) -> (Harness, Entity<StartBox>, Vec<PathBuf>) {
    let mut h = Harness::sized(name, width);
    h.open_workspace();
    let pinned: Vec<PathBuf> = (0..folders)
        .map(|n| folder(&h, &format!("f{n:02}")))
        .collect();
    super::sessions::hook_beside_this_test();
    let fake = fake_claude(&h);
    let first = h.root.join("first");
    fs::create_dir_all(&first).expect("the first account");
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        accounts: further
            .iter()
            .map(|id| Account {
                id: (*id).into(),
                name: capitalised(id),
                colour: "teal".into(),
                ..Account::default()
            })
            .collect(),
        pinned_folders: pinned.clone(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let area = area(&h);
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            a.set_context(ws, settings);
            a.set_first_account(First {
                json: first.join(".claude.json"),
                dir: first,
            });
        });
    });
    let start = open(&mut h, launch);
    (h, start, pinned)
}

fn capitalised(id: &str) -> String {
    let mut chars = id.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(chars).collect()
}

fn part(name: &str) -> Option<Bounds<Pixels>> {
    parts::BOUNDS.with_borrow(|b| b.get(name).copied())
}

fn drawn(name: &str) -> Bounds<Pixels> {
    part(name).unwrap_or_else(|| panic!("no {name} part"))
}

const FOUR: [&str; 4] = ["work", "home", "lab", "club"];

#[test]
fn one_account_is_narrow_and_lists_no_accounts() {
    let (h, _, _) = box_with("start-box-one", 1000.0, Launch::Shell, &[], 2);
    assert_eq!(drawn("box").size.width, px(360.0));
    assert_eq!(part("accounts"), None);
    h.finish();
}

#[test]
fn five_accounts_and_twenty_folders_scroll_apart() {
    let (mut h, start, _) = box_with("start-box-five", 1000.0, Launch::Shell, &FOUR, 20);
    assert_eq!(drawn("box").size.width, px(580.0));
    assert_eq!(drawn("folders").size.height, px(280.0));
    assert_eq!(drawn("accounts").size.height, px(140.0));
    let before = (drawn("search"), drawn("go"));
    let position = drawn("folders").center();
    h.update(|window, cx| {
        let event = PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.0), px(-200.0))),
            ..ScrollEvent::default()
        });
        window.dispatch_event(event, cx);
    });
    h.settle();
    assert!(start.read_with(&h.cx, |b, _| b.folders_scrolled()));
    assert_eq!((drawn("search"), drawn("go")), before);
    h.finish();
}

#[test]
fn a_narrow_window_has_one_column() {
    let (h, _, _) = box_with("start-box-narrow", 640.0, Launch::Shell, &FOUR, 2);
    assert_eq!(drawn("box").size.width, px(360.0));
    assert!(drawn("accounts").top() >= drawn("folders").bottom());
    h.finish();
}

#[test]
fn a_picked_account_survives_a_folder_change() {
    let (mut h, start, _) = box_with("start-box-pick", 1000.0, Launch::Shell, &["work"], 2);
    h.update(|_, cx| start.update(cx, |b, cx| b.pick(Some("work".into()), cx)));
    h.press("down");
    let account = start.read_with(&h.cx, |b, cx| b.account(cx));
    assert_eq!(account.as_deref(), Some("work"));
    h.type_text("f0");
    let account = start.read_with(&h.cx, |b, cx| b.account(cx));
    assert_eq!(account.as_deref(), Some("work"));
    h.finish();
}

#[test]
fn signed_out_signs_in_for_claude_and_a_shell_starts() {
    let (mut h, start, pinned) = box_with("start-box-signed-out", 1000.0, Launch::Claude, &[], 1);
    h.wait_for("the login to be read", |h| {
        start.read_with(&h.cx, |b, cx| b.signed_out(cx))
    });
    h.press("enter");
    assert!(start.read_with(&h.cx, |b, _| b.signing()), "no sign-in");
    assert_eq!(terminals(&h), 0);
    h.press("escape");

    let start = open(&mut h, Launch::Shell);
    h.wait_for("the login to be read", |h| {
        start.read_with(&h.cx, |b, cx| b.signed_out(cx))
    });
    h.press("enter");
    started_in(&mut h, &pinned[0]);
    assert_eq!(terminals(&h), 1);
    h.finish();
}

fn focused(h: &mut Harness, start: &Entity<StartBox>) -> Option<&'static str> {
    let start = start.clone();
    h.settle();
    h.update(|window, cx| start.read(cx).focused(window, cx))
}

#[test]
fn tab_goes_round_search_folders_accounts_and_start() {
    let (mut h, start, _) = box_with("start-box-tab", 1000.0, Launch::Shell, &["work"], 2);
    assert_eq!(focused(&mut h, &start), Some("search"));
    for expected in ["folders", "browse", "accounts", "go", "search"] {
        h.press("tab");
        assert_eq!(focused(&mut h, &start), Some(expected), "tab");
    }
    for expected in ["go", "accounts", "browse", "folders", "search"] {
        h.press("shift-tab");
        assert_eq!(focused(&mut h, &start), Some(expected), "shift-tab");
    }
    h.finish();
}

#[test]
fn arrows_move_the_focused_list_and_enter_starts() {
    let (mut h, start, pinned) = box_with("start-box-arrows", 1000.0, Launch::Shell, &["work"], 2);
    for _ in 0..3 {
        h.press("tab");
    }
    assert_eq!(focused(&mut h, &start), Some("accounts"));
    h.press("down");
    let account = start.read_with(&h.cx, |b, cx| b.account(cx));
    assert_eq!(account.as_deref(), Some("work"));
    let folder = start.read_with(&h.cx, |b, cx| b.selected_folder(cx));
    assert_eq!(folder.as_ref(), Some(&pinned[0]));
    h.press("enter");
    started_in(&mut h, &pinned[0]);
    assert_eq!(terminals(&h), 1);
    let area = area(&h);
    let env = area.read_with(&h.cx, |a, cx| {
        let terminal = a.active_terminal(MAIN_WINDOW).expect("a terminal");
        let view = a.view(terminal).expect("a view").read(cx);
        view.handle().spec().env.clone()
    });
    let work = h.dirs.data_dir().join("accounts").join("work");
    let under = env
        .iter()
        .find(|(name, _)| name == kiln_core::accounts::ENV_CLAUDE_DIR)
        .map(|(_, dir)| PathBuf::from(dir));
    assert_eq!(under, Some(work));
    h.finish();
}

#[test]
fn save_keeps_the_pins_and_accounts_chosen_while_settings_was_open() {
    let mut h = Harness::new("start-box-settings-save");
    h.open_workspace();
    let alpha = folder(&h, "alpha");
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.open_settings(window, cx)));
    let page = h
        .view
        .read_with(&h.cx, |v, _| v.settings_view().cloned())
        .expect("settings view");

    pin(&mut h, &alpha);
    let used = FolderChange::Used {
        folder: alpha.clone(),
        account: None,
    };
    let area = area(&h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.change_folders(used, cx)));
    let load = |h: &Harness| Settings::load_from(&h.dirs).expect("settings");
    h.wait_for("the folder to be written", |h| {
        !load(h).folder_accounts.is_empty()
    });
    h.cx.update(|cx| page.update(cx, |p, cx| p.save(cx)));
    h.settle();

    let saved = load(&h);
    assert_eq!(saved.pinned_folders, [alpha]);
    assert_eq!(saved.folder_accounts.len(), 1);
    h.view.read_with(&h.cx, |v, _| {
        assert_eq!(v.settings_for_test().pinned_folders, saved.pinned_folders);
        assert_eq!(v.settings_for_test().folder_accounts, saved.folder_accounts);
    });
    h.finish();
}
