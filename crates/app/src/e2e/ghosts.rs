//! The Ghosts panel and Ghosts as the app's work (59.1), from a snapshot put in by hand: the
//! director itself is tested in `core` and `terminal_area/ghosts.rs`.

use std::time::{Duration, Instant};

use gpui::{Entity, point, px};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::workspace::Workspace;

use super::Harness;
use super::sessions::area;
use crate::background;
use crate::close_prompt::Target;
use crate::ghosts_model::{Group, Passed, Row, Snapshot};
use crate::ghosts_panel::GhostsPanel;
use crate::terminal_area::TerminalArea;

fn row(n: usize) -> Row {
    Row {
        ticket: format!("T-{n}"),
        title: format!("Ticket number {n}"),
        group: Group::Working,
        stage: "Testing",
        icon: "icons/square-terminal.svg",
        repo: "one".into(),
        pr: None,
        since: None,
        tokens: 10,
        reason: None,
        passed: vec![Passed {
            label: "Testing",
            secs: 60,
            tokens: 10,
        }],
        branch: Some(format!("kiln/T-{n}")),
        base: Some("main".into()),
        stack: Vec::new(),
        doing: None,
        can_stop: true,
        can_start: false,
        can_open: true,
        taken: false,
    }
}

fn publish(h: &mut Harness, area: &Entity<TerminalArea>, rows: usize, own: usize) {
    let view = Snapshot {
        rows: (1..=rows).map(row).collect(),
        running: own,
        own,
        allowed: 2,
        ..Snapshot::default()
    };
    h.update(|_, cx| area.update(cx, |a, cx| a.set_ghosts(view, cx)));
}

fn open_panel(h: &mut Harness) -> Entity<GhostsPanel> {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_ghosts_open(true, window, cx)));
    h.cx.run_until_parked();
    view.read_with(&h.cx, |v, _| v.ghosts_panel().cloned())
        .expect("the Ghosts panel")
}

#[test]
fn growing_one_of_thirty_rows_keeps_the_scroll_position() {
    let mut h = Harness::new("ghosts-panel");
    h.open_workspace();
    let area = area(&mut h);
    publish(&mut h, &area, 30, 0);
    let panel = open_panel(&mut h);
    let scroll = panel.read_with(&h.cx, |p, _| p.scroll().clone());
    assert!(scroll.max_offset().y > px(0.0), "30 rows scroll");

    scroll.set_offset(point(px(0.0), px(-200.0)));
    for ticket in ["T-8", "T-8", "T-9"] {
        h.update(|_, cx| panel.update(cx, |p, cx| p.toggle(ticket, cx)));
        h.cx.run_until_parked();
        assert_eq!(scroll.offset().y, px(-200.0));
    }
}

#[test]
fn a_pull_request_to_be_merged_is_asked_about_on_quit() {
    let mut h = Harness::new("ghosts-merging");
    h.open_workspace();
    let area = area(&mut h);
    let view = Snapshot {
        rows: vec![row(1)],
        merging: 1,
        ..Snapshot::default()
    };
    h.update(|_, cx| area.update(cx, |a, cx| a.set_ghosts(view, cx)));
    area.update(&mut h.cx, |a, cx| {
        assert_eq!(a.kept_count(), 1);
        a.check_awake(Instant::now(), cx);
        assert!(
            !a.awake.held(),
            "waiting on checks does not hold the computer"
        );
    });

    assert!(h.update(|_, cx| area.update(cx, |a, cx| a.ask_close_running(Target::Quit, cx))));
    let text = area.read_with(&h.cx, |a, _| a.close_prompt_text(MAIN_WINDOW, None));
    assert_eq!(
        text.as_deref(),
        Some("1 Ghost is still working. Quit Kiln and end it?")
    );
}

/// The settings file leaves Ghosts off, so the thread makes no director.
#[test]
fn another_workspace_gets_its_own_director() {
    let mut h = Harness::new("ghosts-switch");
    h.open_workspace();
    let area = area(&mut h);
    let (ws, mut settings) = area.read_with(&h.cx, |a, _| {
        (
            a.workspace().expect("a Workspace").clone(),
            a.settings().expect("Settings"),
        )
    });
    settings.ghosts.on = true;
    let temp = tempfile::tempdir().expect("a folder");
    let other = Workspace::init(temp.path(), "kiln").expect("a second Workspace");
    let directed = |h: &mut Harness, ws: &Workspace| {
        let (ws, settings) = (ws.clone(), settings.clone());
        let root = ws.root().to_path_buf();
        area.update(&mut h.cx, |a, _| a.set_context(ws, settings));
        h.cx.advance_clock(Duration::from_secs(1));
        h.cx.run_until_parked();
        area.read_with(&h.cx, |a, _| {
            assert_eq!(a.directed_root(), Some(root.as_path()));
        });
    };
    directed(&mut h, &ws);
    publish(&mut h, &area, 1, 1);
    directed(&mut h, &other);
    area.read_with(&h.cx, |a, _| assert!(a.ghosts().rows.is_empty()));
}

#[test]
fn a_ghost_at_work_outlives_the_window_and_is_asked_about_on_quit() {
    let mut h = Harness::new("ghosts-background");
    h.open_workspace();
    let area = area(&mut h);
    publish(&mut h, &area, 1, 1);
    area.update(&mut h.cx, |a, cx| {
        assert_eq!(a.kept_count(), 1);
        a.check_awake(Instant::now(), cx);
        assert!(a.awake.held(), "a Ghost keeps the computer awake");
    });

    assert!(h.update(|_, cx| area.update(cx, |a, cx| a.ask_close_running(Target::Quit, cx))));
    let text = area.read_with(&h.cx, |a, _| a.close_prompt_text(MAIN_WINDOW, None));
    assert_eq!(
        text.as_deref(),
        Some("1 Ghost is still working. Quit Kiln and end it?")
    );
    h.update(|_, cx| area.update(cx, |a, cx| a.keep_open(cx)));

    let view = h.view.clone();
    h.update(|window, cx| {
        if view.update(cx, |v, cx| v.close_main(window, cx)) {
            window.remove_window();
        }
    });
    h.cx.run_until_parked();
    area.update(&mut h.cx, |a, cx| {
        assert!(a.hidden());
        a.check_background(cx);
    });
    h.cx.run_until_parked();
    assert!(!h.cx.update(|cx| background::has_quit(cx)));
}
