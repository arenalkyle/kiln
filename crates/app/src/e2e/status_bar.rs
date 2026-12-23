//! The status bar with a Claude Session and the usage Claude Code reports for it, and the folder
//! line above each terminal.

use gpui::{Entity, point, px};
use kiln_core::layout::Axis;
use kiln_core::settings::Settings;
use kiln_core::terminal::AgentPhase;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::scroll::{down, up};
use super::sessions::{active, area, fake_claude, hook_beside_this_test};
use crate::session_bar::Launch;
use crate::terminal_header::{PLACE_LINE, place_line};
use crate::ticker::Ticker;
use crate::tokens::space;

/// A window `width` wide with a Claude Session whose statusline has reported.
fn claude_with_usage(name: &str, width: f32) -> (Harness, Entity<Ticker>) {
    hook_beside_this_test();
    let mut h = Harness::sized(name, width);
    h.open_workspace();
    let fake = fake_claude(&h);
    let area = area(&mut h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let ws = h.root.join("ws");
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
            a.set_cwd(cwd);
            a.start(MAIN_WINDOW, Launch::Claude, None, cx);
        });
    });
    h.wait_for("the Session's tab", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW).is_some())
    });
    let (_, t) = active(&mut h, &area);
    h.wait_for("the agent's process", |_| {
        t.agent_phase() == AgentPhase::Running
    });
    h.wait_for("the Session's chip", |h| {
        area.read_with(&h.cx, |a, _| !a.chips().is_empty())
    });
    let session = area.read_with(&h.cx, |a, _| a.chips()[0].session.clone());

    // Times that round to the same words for the next minute.
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let payload = format!(
        r#"{{"session_id":"c1","model":{{"id":"claude-opus-5-6","display_name":"Opus 5.6"}},"context_window":{{"used_percentage":78}},"cost":{{"total_cost_usd":1.25,"total_lines_added":156,"total_lines_removed":23}},"prompt_cache":{{"warm":true,"ttl":"1h","expires_at":{}}},"rate_limits":{{"five_hour":{{"used_percentage":93,"resets_at":{}}},"seven_day":{{"used_percentage":41,"resets_at":{}}}}}}}"#,
        now + 42 * 60,
        now + 135 * 60,
        now + 76 * 3600,
    );
    let ts = OffsetDateTime::now_utc()
        .format(&kiln_core::time::format_description::well_known::Rfc3339)
        .expect("a time");
    let line = format!(r#"{{"v":1,"ts":"{ts}","session":"{session}","payload":{payload}}}"#);
    let dir = h.dirs.statusline_dir();
    std::fs::create_dir_all(&dir).expect("statusline dir");
    std::fs::write(dir.join(format!("{session}.json")), line).expect("a snapshot");

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let texts = |h: &Harness| -> Vec<String> {
        ticker.read_with(&h.cx, |t, cx| {
            t.segments(cx).into_iter().map(|s| s.text()).collect()
        })
    };
    h.wait_for("the Session's usage", |h| {
        texts(h).iter().any(|t| t == "context 78%")
    });
    (h, ticker)
}

#[test]
fn a_900_px_window_has_no_overlap() {
    let (mut h, ticker) = claude_with_usage("status-narrow", 900.0);
    h.settle();
    let painted = |key| {
        ticker
            .read_with(&h.cx, |t, _| t.painted(key))
            .expect("painted")
    };
    let (usage, strip) = (painted("usage"), painted("strip"));
    assert!(strip.right() <= px(900.0), "strip {strip:?}");
    assert!(
        usage.left() >= strip.left() && usage.right() <= strip.right(),
        "usage {usage:?} in {strip:?}"
    );
    h.screenshot_pending("status-bar-narrow");
    h.finish();
}

#[test]
fn usage_of_the_focused_claude_session_is_in_the_bar() {
    let (mut h, ticker) = claude_with_usage("status-bar", 1000.0);
    let texts = |h: &Harness| -> Vec<String> {
        ticker.read_with(&h.cx, |t, cx| {
            t.segments(cx).iter().map(|s| s.text()).collect()
        })
    };
    let shown = texts(&h);
    for want in ["Opus 5.6", "cache 42m", "5h 93%"] {
        assert!(shown.iter().any(|t| t == want), "{want} in {shown:?}");
    }
    let resets = ticker.read_with(&h.cx, |t, cx| t.segments(cx)[0].reset.clone());
    assert_eq!(resets.as_deref(), Some("resets in 2h 15m"));
    h.screenshot_pending("status-bar");

    // The models open the usage table; Esc, and then a press elsewhere, close it.
    let panel = ticker.read_with(&h.cx, |t, _| t.usage_panel().clone());
    let is_open = |h: &Harness| panel.read_with(&h.cx, |p, _| p.is_open());
    let models = ticker
        .read_with(&h.cx, |t, _| t.painted("usage-models"))
        .expect("the models in the bar")
        .center();
    let click = |h: &mut Harness, at| {
        down(h, at);
        up(h, at);
    };
    click(&mut h, models);
    assert!(is_open(&h), "a click opens the table");
    h.press("escape");
    assert!(!is_open(&h), "Esc closes it");
    click(&mut h, models);
    click(&mut h, models);
    assert!(!is_open(&h), "a second click closes it");
    click(&mut h, models);
    click(&mut h, point(px(500.0), px(200.0)));
    assert!(!is_open(&h), "a press outside closes it");

    h.finish();
}

#[test]
fn each_pane_shows_its_folder_above_the_terminal() {
    let mut h = Harness::new("place-line");
    h.open_workspace();
    let area = area(&mut h);
    let dirs = [h.root.join("alpha-folder"), h.root.join("beta-folder")]
        .map(|d| std::path::absolute(d).expect("absolute"));
    for dir in &dirs {
        std::fs::create_dir_all(dir).expect("folder");
    }
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let first = active(&mut h, &area);
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the second terminal", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW) != Some(first.0)
        })
    });
    let second = active(&mut h, &area);
    for ((_, t), dir) in [&first, &second].into_iter().zip(&dirs) {
        t.write(format!("cd \"{}\"\r", dir.display()).as_bytes());
    }
    let folder =
        |h: &Harness, id| area.read_with(&h.cx, |a, _| place_line(a.header(id), None).folder);
    h.wait_for("both folders", |h| {
        [(first.0, "alpha-folder"), (second.0, "beta-folder")]
            .into_iter()
            .all(|(id, name)| folder(h, id).is_some_and(|f| f.ends_with(name)))
    });
    h.settle();

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let bar = ticker.read_with(&h.cx, |t, cx| t.segments(cx));
    assert!(
        bar.iter().all(|s| !s.text().contains("-folder")),
        "no folder in the status bar: {bar:?}"
    );

    // The line takes its height off the top of the grid and off its rows. The pane bounds are
    // those inside its border.
    for (id, terminal) in [&first, &second] {
        let (pane, view) = area.read_with(&h.cx, |a, _| {
            let pane = a.layout().pane_of(*id).expect("pane");
            let bounds = a.pane_bounds().borrow()[&(MAIN_WINDOW, pane)];
            (bounds, a.terminal_view(*id).expect("view"))
        });
        let (top, cell) = view.read_with(&h.cx, |v, _| v.rows_at());
        let above = PLACE_LINE + space::SM.as_f32();
        assert_eq!(top, pane.top() + px(above));
        let height = pane.size.height.as_f32() - above - space::SM.as_f32();
        // A display-sized count of rows.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rows = (height / cell) as usize;
        assert_eq!(terminal.with_model(|m| m.size().lines), rows);
    }
    h.finish();
}
