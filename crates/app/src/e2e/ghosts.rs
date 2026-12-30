//! The Ghosts panel and Ghosts as the app's work (59.1), from a snapshot put in by hand: the
//! director itself is tested in `core` and `terminal_area/ghosts.rs`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{Entity, point, px};
use kiln_core::ghost::director::{Runner, load_state_of, stop_requests};
use kiln_core::ghost::run::{Outcome, Step, StepResult};
use kiln_core::session::SessionId;
use kiln_core::settings::{Repo, Settings};
use kiln_core::ticket::{AGENT_READY_LABEL, Ticket, allow_agent_ready, create_ticket};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::workspace::Workspace;

use super::Harness;
use super::sessions::{area, click};
use crate::background;
use crate::close_prompt::Target;
use crate::ghosts_model::{Group, Passed, Row, Snapshot};
use crate::ghosts_panel::{GhostsEvent, GhostsPanel};
use crate::terminal_area::TerminalArea;
use crate::tokens::HIT_TARGET;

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

pub(super) fn open_panel(h: &mut Harness) -> Entity<GhostsPanel> {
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
fn a_switch_to_a_workspace_with_saved_runs_directs_them_with_ghosts_off() {
    let mut h = Harness::new("ghosts-switch-saved");
    h.open_workspace();
    let area = area(&mut h);
    let settings = area.read_with(&h.cx, |a, _| a.settings().expect("Settings"));
    let temp = tempfile::tempdir().expect("a folder");
    let other = Workspace::init(temp.path(), "kiln").expect("a second Workspace");
    let saved = serde_json::json!({ "v": 2, "runs": [{ "ticket": "kiln-1", "todo": "build" }] });
    let file = h.dirs.usage_file().with_file_name("ghosts.json");
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("folder");
    std::fs::write(file, saved.to_string()).expect("runs");
    area.read_with(&h.cx, |a, _| assert_eq!(a.directed_root(), None));
    let root = other.root().to_path_buf();
    area.update(&mut h.cx, |a, _| a.set_context(other, settings));
    h.cx.advance_clock(Duration::from_secs(1));
    h.cx.run_until_parked();
    area.read_with(&h.cx, |a, _| {
        assert_eq!(a.directed_root(), Some(root.as_path()));
    });
}

struct Slow(Arc<AtomicBool>);

impl Runner for Slow {
    fn step(&self, _: &Settings, step: &Step, stop: &AtomicBool) -> kiln_core::Result<StepResult> {
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_secs(2));
        self.0.store(true, Ordering::SeqCst);
        Ok(StepResult {
            session: step.id.clone().unwrap_or_else(SessionId::generate),
            conversation: String::new(),
            ran: true,
            outcome: Outcome::Stopped,
            first_request_tokens: None,
            output_tokens: None,
        })
    }

    fn checks(&self, _: &Path, _: &[String], _: &AtomicBool) -> kiln_core::Result<Option<String>> {
        Ok(None)
    }
}

fn git(dir: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git");
    assert!(done.success(), "git {args:?}");
}

#[test]
fn quitting_returns_at_once_while_a_step_ends() {
    let mut h = Harness::absolute("ghosts-quit");
    let ws = h.open_workspace();
    let repo = tempfile::tempdir().expect("folder");
    git(repo.path(), &["init", "-q"]);
    git(repo.path(), &["commit", "-qm", "start", "--allow-empty"]);
    let mut settings = Settings::load_from(&h.dirs).expect("settings");
    settings.repos = vec![Repo {
        name: "app".into(),
        path: repo.path().to_owned(),
        ..Repo::default()
    }];
    settings.ghosts.on = true;
    settings.save_to(&h.dirs).expect("settings");
    let id = create_ticket(&ws, "One", None).expect("Ticket").id;
    let path = ws.tickets_dir().join(format!("{id}.md"));
    let mut ticket = Ticket::read(&path).expect("Ticket");
    ticket.repo = Some("app".into());
    ticket.labels = vec![AGENT_READY_LABEL.into()];
    ticket.save(&path).expect("Ticket");
    allow_agent_ready(&h.dirs, &ws, &ticket).expect("allowed");

    let ended = Arc::new(AtomicBool::new(false));
    let area = area(&mut h);
    area.update(&mut h.cx, |a, _| {
        a.set_context(ws.clone(), settings.clone());
        a.direct_ghosts_with(Arc::new(Slow(ended.clone())));
    });
    let id = id.to_string();
    h.wait_for("the Ghost", |h| {
        let (state, _) = load_state_of(&h.dirs, &ws).expect("state");
        state.runs.get(&id).is_some_and(|r| r.running)
    });

    let start = Instant::now();
    h.cx.update(background::quit_now);
    let took = start.elapsed();
    assert!(took < Duration::from_millis(100), "{took:?}");
    h.cx.advance_clock(Duration::from_millis(500));
    h.settle();
    assert!(!h.cx.update(|cx| background::has_quit(cx)));

    let end = Instant::now() + Duration::from_secs(30);
    while !ended.load(Ordering::SeqCst) {
        assert!(Instant::now() < end, "the step did not end");
        std::thread::sleep(Duration::from_millis(10));
    }
    h.wait_for("the quit", |h| h.cx.update(|cx| background::has_quit(cx)));
    h.finish();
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

pub(super) fn emit(h: &mut Harness, panel: &Entity<GhostsPanel>, event: GhostsEvent) {
    h.update(|_, cx| panel.update(cx, |_, cx| cx.emit(event)));
    h.cx.run_until_parked();
}

#[test]
fn the_panels_switch_is_the_settings_value() {
    let mut h = Harness::new("ghosts-switch-value");
    h.open_workspace();
    let area = area(&mut h);
    let panel = open_panel(&mut h);
    for on in [true, false] {
        emit(&mut h, &panel, GhostsEvent::SetOn(on));
        assert_eq!(
            Settings::load_from(&h.dirs).expect("settings").ghosts.on,
            on
        );
        let shown = area.read_with(&h.cx, |a, _| a.settings().expect("Settings"));
        assert_eq!(shown.ghosts.on, on);
    }
}

#[test]
fn a_model_chosen_in_the_panel_is_saved_alone() {
    let mut h = Harness::new("ghosts-models");
    h.open_workspace();
    let panel = open_panel(&mut h);
    let models = |h: &Harness| {
        let models = Settings::load_from(&h.dirs).expect("settings").models;
        (models.build, models.review)
    };
    let pair = |build: &str, review: &str| (build.to_owned(), review.to_owned());
    assert_eq!(models(&h), pair("sonnet", "haiku"));
    emit(&mut h, &panel, GhostsEvent::SetReview("opus".into()));
    assert_eq!(models(&h), pair("sonnet", "opus"));
    emit(&mut h, &panel, GhostsEvent::SetBuild("haiku".into()));
    assert_eq!(models(&h), pair("haiku", "opus"));
}

/// The panel's bounds, and the header controls' with their bounds, as drawn now.
fn header_controls(
    h: &Harness,
    panel: &Entity<GhostsPanel>,
) -> (
    gpui::Bounds<gpui::Pixels>,
    Vec<(&'static str, gpui::Bounds<gpui::Pixels>)>,
) {
    let at = |name: &'static str| {
        panel
            .read_with(&h.cx, |p, _| p.mark_bounds(name))
            .unwrap_or_else(|| panic!("{name} is drawn"))
    };
    let names = [
        "ghosts-title",
        "ghosts-switch",
        "ghosts-views",
        "ghosts-view-list",
        "ghosts-view-tree",
        "ghosts-close",
        "ghosts-build",
        "ghosts-review",
    ];
    (at("ghosts-panel"), names.map(|n| (n, at(n))).to_vec())
}

/// How many lines the controls sit on: centres closer than 1 px share a line.
fn lines(controls: &[(&str, gpui::Bounds<gpui::Pixels>)]) -> usize {
    let mut centres: Vec<f32> = controls
        .iter()
        .map(|(_, b)| f32::from(b.center().y))
        .collect();
    centres.sort_by(f32::total_cmp);
    1 + centres.windows(2).filter(|w| w[1] - w[0] >= 1.0).count()
}

fn assert_header_bounds(
    outer: gpui::Bounds<gpui::Pixels>,
    controls: &[(&str, gpui::Bounds<gpui::Pixels>)],
) {
    for (name, inner) in controls {
        assert!(
            inner.size.width > px(0.0)
                && inner.left() >= outer.left()
                && inner.right() <= outer.right()
                && inner.top() >= outer.top()
                && inner.bottom() <= outer.bottom(),
            "{name} {inner:?} in {outer:?}"
        );
    }
    for (name, inner) in controls.iter().filter(|(n, _)| *n != "ghosts-title") {
        assert!(
            (inner.size.height - HIT_TARGET).abs() < px(0.5),
            "{name} is 28 px high: {inner:?}"
        );
    }
    let at = |name: &str| controls.iter().find(|(n, _)| *n == name).map(|(_, b)| *b);
    let title = at("ghosts-title").expect("title is drawn");
    let build = at("ghosts-build").expect("build is drawn");
    assert!(
        (title.left() - build.left()).abs() < px(1.0),
        "one left edge: {title:?} {build:?}"
    );
}

#[test]
fn the_header_is_two_rows_at_320_px() {
    let mut h = Harness::new("ghosts-header-320");
    h.open_workspace();
    let panel = open_panel(&mut h);
    h.settle();
    let (outer, controls) = header_controls(&h, &panel);
    assert!(
        outer.size.width <= px(320.0) && outer.size.width >= px(318.0),
        "{outer:?}"
    );
    assert_header_bounds(outer, &controls);
    assert_eq!(lines(&controls), 2, "{controls:?}");
    let at = |name: &str| controls.iter().find(|(n, _)| *n == name).map(|(_, b)| *b);
    let list = at("ghosts-view-list").expect("List is drawn");
    let tree = at("ghosts-view-tree").expect("Tree is drawn");
    assert!(
        (list.right() - tree.left()).abs() < px(0.5),
        "{list:?} {tree:?}"
    );
}

#[test]
fn the_header_wraps_to_three_rows_at_200_px() {
    let mut h = Harness::sized("ghosts-header-200", 480.0);
    h.open_workspace();
    let panel = open_panel(&mut h);
    h.settle();
    let (outer, controls) = header_controls(&h, &panel);
    assert!(
        outer.size.width <= px(200.0) && outer.size.width >= px(198.0),
        "{outer:?}"
    );
    assert_header_bounds(outer, &controls);
    assert_eq!(lines(&controls), 3, "{controls:?}");
}

#[test]
fn list_and_tree_are_one_choice() {
    let mut h = Harness::new("ghosts-views-choice");
    h.open_workspace();
    let panel = open_panel(&mut h);
    h.settle();
    let choose = |h: &mut Harness, name: &str| {
        let at = panel
            .read_with(&h.cx, |p, _| p.mark_bounds(name))
            .expect("the view button is drawn");
        click(h, at.center());
        h.settle();
        panel.read_with(&h.cx, |p, _| p.shows_tree())
    };
    assert!(!panel.read_with(&h.cx, |p, _| p.shows_tree()));
    assert!(choose(&mut h, "ghosts-view-tree"));
    assert!(choose(&mut h, "ghosts-view-tree"));
    assert!(!choose(&mut h, "ghosts-view-list"));
    assert!(!choose(&mut h, "ghosts-view-list"));
}

#[test]
fn stop_all_is_drawn_only_while_a_ghost_works() {
    let mut h = Harness::new("ghosts-stop-all-shown");
    h.open_workspace();
    let area = area(&mut h);
    let show = |h: &mut Harness, rows: Vec<Row>| {
        let view = Snapshot {
            rows,
            ..Snapshot::default()
        };
        h.update(|_, cx| area.update(cx, |a, cx| a.set_ghosts(view, cx)));
        h.settle();
    };
    show(&mut h, Vec::new());
    let panel = open_panel(&mut h);
    h.settle();
    let drawn = |h: &Harness| {
        panel
            .read_with(&h.cx, |p, _| p.mark_bounds("ghosts-stop-all"))
            .is_some()
    };
    assert!(!drawn(&h));
    show(&mut h, vec![row(1)]);
    assert!(drawn(&h));
    let (outer, controls) = header_controls(&h, &panel);
    let stop = panel
        .read_with(&h.cx, |p, _| p.mark_bounds("ghosts-stop-all"))
        .expect("Stop all is drawn");
    assert!(
        controls.iter().all(|(_, b)| stop.top() > b.bottom()),
        "{stop:?} {controls:?}"
    );
    assert!(
        outer.bottom() - stop.bottom() < px(8.0),
        "{stop:?} {outer:?}"
    );
    show(
        &mut h,
        vec![Row {
            group: Group::Queued,
            ..row(3)
        }],
    );
    assert!(!drawn(&h));
}

#[test]
fn stop_all_asks_once_and_stops_every_working_ghost() {
    let mut h = Harness::new("ghosts-stop-all");
    let ws = h.open_workspace();
    let area = area(&mut h);
    let queued = Row {
        group: Group::Queued,
        ..row(3)
    };
    let show = |h: &mut Harness, rows: Vec<Row>| {
        let view = Snapshot {
            rows,
            ..Snapshot::default()
        };
        h.update(|_, cx| area.update(cx, |a, cx| a.set_ghosts(view, cx)));
        h.settle();
    };
    show(&mut h, vec![row(1), row(2), queued.clone()]);
    let panel = open_panel(&mut h);
    h.settle();
    let drawn = |h: &Harness| {
        panel
            .read_with(&h.cx, |p, _| p.mark_bounds("ghosts-stop-all"))
            .is_some()
    };
    let press = |h: &mut Harness| {
        h.update(|_, cx| panel.update(cx, |p, cx| p.press_stop_all(cx)));
        h.settle();
    };
    assert!(drawn(&h));

    press(&mut h);
    assert!(stop_requests(&h.dirs, &ws).is_empty());
    press(&mut h);
    h.wait_for("the stop requests", |h| {
        stop_requests(&h.dirs, &ws).len() == 2
    });
    let asked: Vec<String> = stop_requests(&h.dirs, &ws).into_iter().collect();
    assert_eq!(asked, ["T-1", "T-2"]);

    show(&mut h, vec![queued]);
    assert!(!drawn(&h));
}
