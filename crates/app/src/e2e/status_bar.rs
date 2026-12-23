//! The status bar with a Claude Session and the usage Claude Code reports for it.

use kiln_core::settings::Settings;
use kiln_core::terminal::AgentPhase;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{active, area, fake_claude, hook_beside_this_test};
use crate::session_bar::Launch;

#[test]
fn usage_of_the_focused_claude_session_is_in_the_bar() {
    hook_beside_this_test();
    let mut h = Harness::new("status-bar");
    h.open_workspace();
    let fake = fake_claude(&h);
    let area = area(&mut h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let ws = h.root.join("ws");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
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
        r#"{{"session_id":"c1","model":{{"display_name":"Opus 5.6"}},"context_window":{{"used_percentage":78}},"cost":{{"total_cost_usd":1.25,"total_lines_added":156,"total_lines_removed":23}},"prompt_cache":{{"warm":true,"ttl":"1h","expires_at":{}}},"rate_limits":{{"five_hour":{{"used_percentage":93,"resets_at":{}}},"seven_day":{{"used_percentage":41,"resets_at":{}}}}}}}"#,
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
            t.segments(cx).into_iter().map(|s| s.text).collect()
        })
    };
    h.wait_for("the Session's usage", |h| {
        texts(h).iter().any(|t| t == "context 78%")
    });
    let shown = texts(&h);
    for want in ["Opus 5.6", "cache 42m", "5h 93%", "resets in 2h 15m"] {
        assert!(shown.iter().any(|t| t == want), "{want} in {shown:?}");
    }
    h.screenshot_pending("status-bar");
    h.finish();
}
