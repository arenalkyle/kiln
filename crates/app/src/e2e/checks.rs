//! The check button and its log, with a fake Claude whose hook events are written by hand.

use kiln_core::events::append_line;
use kiln_core::settings::Settings;
use kiln_core::terminal::AgentPhase;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::scroll::{down, up};
use super::sessions::{active, area, fake_claude, hook_beside_this_test, wait_greeting};
use crate::session_bar::Launch;

#[test]
fn a_run_appears_goes_out_of_date_and_opens_its_log() {
    hook_beside_this_test();
    let mut h = Harness::sized("checks", 900.0);
    h.open_workspace();
    let fake = fake_claude(&h);
    let area = area(&mut h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        tickets_enabled: false,
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let ws = h.root.join("ws");
    let cwd = h.neutral().to_path_buf();
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
            a.set_cwd(cwd.clone());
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
    wait_greeting(&mut h, &t);
    h.wait_for("the Session's chip", |h| {
        area.read_with(&h.cx, |a, _| !a.chips().is_empty())
    });
    let session = area.read_with(&h.cx, |a, _| a.chips()[0].session.clone());
    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    let folder = cwd.display().to_string().replace('\\', "/");
    let hook = |payload: serde_json::Value| {
        let ts = OffsetDateTime::now_utc()
            .format(&kiln_core::time::format_description::well_known::Rfc3339)
            .expect("a time");
        let mut payload = payload;
        payload["cwd"] = serde_json::json!(folder);
        let line = serde_json::json!({"v": 1, "ts": ts, "session": session, "payload": payload});
        append_line(&log, &format!("{line}\n")).expect("event log");
    };
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let shown = |h: &Harness| {
        ticker.read_with(&h.cx, |t, cx| {
            t.check_label(cx).map(|l| l.text(false, true))
        })
    };

    let command = serde_json::json!({"command": "cargo test"});
    hook(
        serde_json::json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
        "tool_use_id": "1", "tool_input": command}),
    );
    hook(
        serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
        "tool_use_id": "1", "tool_input": command, "tool_response": {
            "stdout": "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n",
            "stderr": "", "interrupted": false}}),
    );
    h.wait_for("the run", |h| shown(h).as_deref() == Some("3/3 pass"));

    hook(
        serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
        "tool_input": {"file_path": format!("{folder}/a.rs")}}),
    );
    h.wait_for("the edit", |h| {
        shown(h).as_deref() == Some("3/3 pass \u{b7} 1 file changed since")
    });
    h.wait_for("the button", |h| {
        ticker.read_with(&h.cx, |t, _| t.painted("checks").is_some())
    });
    h.settle();
    h.settle();
    let painted = |h: &Harness, key: &str| ticker.read_with(&h.cx, |t, _| t.painted(key));
    let button = painted(&h, "checks").expect("the button");
    let strip = painted(&h, "strip").expect("the strip");
    let chips = painted(&h, "chips").expect("the chips");
    assert!(
        button.left() >= strip.left() && button.right() <= chips.left(),
        "button {button:?}, chips {chips:?} in {strip:?}"
    );

    let panel = ticker.read_with(&h.cx, |t, _| t.checks_panel().clone());
    let is_open = |h: &Harness| panel.read_with(&h.cx, |p, _| p.is_open());
    let click = |h: &mut Harness| {
        down(h, button.center());
        up(h, button.center());
    };
    click(&mut h);
    assert!(is_open(&h), "a click opens the log");
    let rows = panel.read_with(&h.cx, |p, cx| p.rows(cx));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].command, "cargo test");
    h.screenshot_pending("checks-log");
    h.focus_app();
    click(&mut h);
    assert!(!is_open(&h), "a second click closes it");
    click(&mut h);
    h.press("escape");
    assert!(!is_open(&h), "Esc closes it");
    h.finish();
}
