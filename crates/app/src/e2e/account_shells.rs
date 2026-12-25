use std::fs;
use std::path::PathBuf;

use gpui::Entity;
use kiln_core::accounts::{self, First};
use kiln_core::layout::Axis;
use kiln_core::restore::RestoreFile;
use kiln_core::settings::Account;
use kiln_core::terminal::{SpawnSpec, TerminalId};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::{Settings, Workspace};

use super::Harness;
use super::sessions::{active, area};
use crate::session_bar::Launch;
use crate::terminal_area::TerminalArea;

fn accounts_set(h: &mut Harness, area: &Entity<TerminalArea>, ws: &Workspace, work: bool) {
    let first = h.root.join("first");
    fs::create_dir_all(&first).expect("the first account");
    let accounts = if work {
        vec![Account {
            id: "work".into(),
            name: "Work".into(),
            colour: "teal".into(),
            ..Account::default()
        }]
    } else {
        Vec::new()
    };
    let settings = Settings {
        accounts,
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let ws = ws.clone();
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            a.set_context(ws, settings);
            a.set_first_account(First {
                json: first.join(".claude.json"),
                dir: first,
            });
        });
    });
}

fn setup(name: &str) -> (Harness, Workspace, Entity<TerminalArea>) {
    let mut h = Harness::new(name);
    let ws = h.open_workspace();
    let area = area(&mut h);
    accounts_set(&mut h, &area, &ws, true);
    (h, ws, area)
}

fn terminals(h: &Harness, area: &Entity<TerminalArea>) -> usize {
    area.read_with(&h.cx, |a, _| a.summary().terminals)
}

fn open_shell(h: &mut Harness, area: &Entity<TerminalArea>, account: Option<&str>) -> TerminalId {
    let folder: PathBuf = h.neutral().to_path_buf();
    let account = account.map(str::to_owned);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.start_in(MAIN_WINDOW, Launch::Shell, Some((folder, account)), cx);
        });
    });
    h.wait_for("the shell", |h| terminals(h, area) == 1);
    active(h, area).0
}

fn second(h: &mut Harness, area: &Entity<TerminalArea>, first: TerminalId) -> SpawnSpec {
    h.wait_for("the second shell", |h| {
        terminals(h, area) == 2
            && area.read_with(&h.cx, |a, _| {
                a.active_terminal(MAIN_WINDOW).is_some_and(|t| t != first)
            })
    });
    active(h, area).1.spec().clone()
}

fn account_dir(spec: &SpawnSpec) -> Option<&str> {
    spec.env
        .iter()
        .find(|(k, _)| k == accounts::ENV_CLAUDE_DIR)
        .map(|(_, v)| v.as_str())
}

fn assert_under_work(h: &Harness, spec: &SpawnSpec) {
    let work = h.dirs.data_dir().join("accounts").join("work");
    assert_eq!(account_dir(spec), Some(work.to_string_lossy().as_ref()));
    for name in accounts::LOGIN_ENV {
        assert!(spec.env_remove.iter().any(|n| n == name), "{name} is kept");
    }
}

#[test]
fn a_split_of_an_account_shell_stays_under_the_account() {
    let (mut h, _ws, area) = setup("account-split");
    let first = open_shell(&mut h, &area, Some("work"));
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    let spec = second(&mut h, &area, first);
    assert_under_work(&h, &spec);
}

#[test]
fn a_new_tab_beside_an_account_shell_stays_under_the_account() {
    let (mut h, _ws, area) = setup("account-tab");
    let first = open_shell(&mut h, &area, Some("work"));
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    let spec = second(&mut h, &area, first);
    assert_under_work(&h, &spec);
}

#[test]
fn a_split_of_your_own_shell_sets_no_account_folder() {
    let (mut h, _ws, area) = setup("account-own");
    let first = open_shell(&mut h, &area, None);
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    let spec = second(&mut h, &area, first);
    assert_eq!(account_dir(&spec), None);
}

fn restarted_with_a_work_shell(name: &str) -> (Harness, Workspace, Entity<TerminalArea>) {
    let (mut h, ws, first) = setup(name);
    open_shell(&mut h, &first, Some("work"));
    h.wait_for("the saved shell", |h| {
        fs::read_to_string(h.dirs.restore_file())
            .ok()
            .and_then(|t| serde_json::from_str::<RestoreFile>(&t).ok())
            .is_some_and(|f| f.tabs().len() == 1)
    });
    h.cx.update(|cx| {
        first.update(cx, |a, cx| {
            a.restore_quit();
            a.close_all(cx);
        });
    });
    h.settle();
    super::restore::restart(&mut h, ws.clone());
    let second = area(&mut h);
    h.wait_for("the offer", |h| {
        second.read_with(&h.cx, |a, _| a.restore_offer().is_some())
    });
    (h, ws, second)
}

#[test]
fn a_restored_account_shell_comes_back_under_the_account() {
    let (mut h, ws, area) = restarted_with_a_work_shell("account-restore");
    accounts_set(&mut h, &area, &ws, true);
    h.cx.update(|cx| area.update(cx, |a, cx| a.restore_run(&[0].into(), cx)));
    h.wait_for("the restored shell", |h| {
        terminals(h, &area) == 1 && area.read_with(&h.cx, |a, _| a.restore_progress().is_none())
    });
    let spec = active(&mut h, &area).1.spec().clone();
    assert_under_work(&h, &spec);
}

#[test]
fn a_shell_of_a_removed_account_stays_on_offer() {
    let (mut h, ws, area) = restarted_with_a_work_shell("account-removed");
    accounts_set(&mut h, &area, &ws, false);
    h.cx.update(|cx| area.update(cx, |a, cx| a.restore_run(&[0].into(), cx)));
    h.wait_for("the end of the restore", |h| {
        area.read_with(&h.cx, |a, _| a.restore_progress().is_none())
    });
    assert_eq!(terminals(&h, &area), 0);
    area.read_with(&h.cx, |a, _| {
        assert_eq!(a.restore_offer().map(|o| o.items.len()), Some(1));
        let notice = a.notice().unwrap_or_default();
        assert!(
            notice.contains(r#"no Claude account "work" in Settings"#),
            "{notice}"
        );
    });
}

fn new_tab_key(h: &mut Harness, area: &Entity<TerminalArea>) {
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.start(MAIN_WINDOW, Launch::Shell, None, cx));
    });
}

#[test]
fn the_new_tab_key_beside_an_account_shell_stays_under_the_account() {
    let (mut h, _ws, area) = setup("account-key");
    let first = open_shell(&mut h, &area, Some("work"));
    new_tab_key(&mut h, &area);
    let spec = second(&mut h, &area, first);
    assert_under_work(&h, &spec);
}

#[test]
fn the_new_tab_key_beside_a_shell_of_a_removed_account_opens_nothing() {
    let (mut h, ws, area) = setup("account-key-removed");
    open_shell(&mut h, &area, Some("work"));
    accounts_set(&mut h, &area, &ws, false);
    new_tab_key(&mut h, &area);
    h.wait_for("an answer", |h| {
        terminals(h, &area) == 2 || area.read_with(&h.cx, |a, _| a.notice().is_some())
    });
    assert_eq!(terminals(&h, &area), 1);
    assert_eq!(
        area.read_with(&h.cx, |a, _| a.notice().map(str::to_owned)),
        Some("Could not start a shell: no such account".to_owned())
    );
}
