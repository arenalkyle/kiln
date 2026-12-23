//! The waiting mark through the real app: a Session with a stand-in `claude` asks for
//! permission in the unfocused pane of a split, is answered, then has a Decision card.

use gpui_component::{Theme, ThemeMode};
use kiln_core::Settings;
use kiln_core::cards::{Card, CardKind, CardStore};
use kiln_core::events::append_line;
use kiln_core::layout::Axis;
use kiln_core::terminal::colors::Palette;
use kiln_core::time::OffsetDateTime;
use kiln_core::time::format_description::well_known::Rfc3339;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{
    active, area, fake_claude, hook_beside_this_test, wait_agent, wait_greeting,
};
use crate::session_bar::Launch;
use crate::waiting::WaitingFor;

fn shots(h: &mut Harness, name: &str) {
    h.screenshot_pending(name);
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending(&format!("{name}-light"));
    h.update(|window, cx| Theme::change(ThemeMode::Dark, Some(window), cx));
    h.settle();
}

#[test]
fn a_session_that_waits_is_marked_until_it_is_answered() {
    hook_beside_this_test();
    let mut h = Harness::new("waiting");
    h.open_workspace();
    let fake = fake_claude(&h);
    let area = area(&mut h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        tickets_enabled: false,
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    let folder = h.neutral().join("work");
    std::fs::create_dir_all(&folder).expect("folder");
    let context = ws.clone();
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_context(context, settings);
            a.set_cwd(folder);
            a.start(MAIN_WINDOW, Launch::Claude, None, cx);
        });
    });
    h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW).is_some() && !a.sessions().is_empty()
        })
    });
    let (claude, t) = active(&mut h, &area);
    wait_agent(&mut h, &t);
    wait_greeting(&mut h, &t);
    h.wait_for("the Session's chip", |h| {
        area.read_with(&h.cx, |a, _| a.session_in(claude).is_some())
    });
    let session = area.read_with(&h.cx, |a, _| {
        a.session_in(claude).expect("a Session").id.clone()
    });

    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the shell beside it", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW).is_some_and(|t| t != claude)
        })
    });
    let (shell, t) = active(&mut h, &area);
    h.wait_for("its prompt", |_| {
        let rows = t.snapshot(false, &Palette::default()).rows;
        rows.iter()
            .map(|r| r.segs.iter().map(|s| s.text.as_str()).collect::<String>())
            .rfind(|r| !r.trim().is_empty())
            .is_some_and(|r| r.trim_end().ends_with(['>', '$', '#', '%']))
    });

    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    let hook = |mut payload: serde_json::Value| {
        payload["cwd"] = serde_json::json!("work");
        let ts = OffsetDateTime::now_utc().format(&Rfc3339).expect("a time");
        let line = serde_json::json!({"v": 1, "ts": ts, "session": session, "payload": payload});
        append_line(&log, &format!("{line}\n")).expect("event log");
    };
    let waits = |h: &mut Harness, what: Option<WaitingFor>| {
        h.wait_for(&format!("{what:?}"), |h| {
            area.read_with(&h.cx, |a, _| a.waiting_for(claude)) == what
        });
        h.settle();
        assert_eq!(area.read_with(&h.cx, |a, _| a.waiting_for(shell)), None);
    };
    let bar = h
        .view
        .read_with(&h.cx, |v, _| v.session_bar().cloned())
        .expect("Session bar");
    let marked = |h: &mut Harness| bar.update(&mut h.cx, |b, cx| b.waiting_terminals(cx));
    assert!(marked(&mut h).is_empty());

    hook(serde_json::json!({"hook_event_name": "UserPromptSubmit", "prompt": "Run the tests"}));
    hook(serde_json::json!({"hook_event_name": "Notification",
        "notification_type": "permission_prompt",
        "message": "Claude needs your permission to use Bash"}));
    waits(&mut h, Some(WaitingFor::Permission));
    assert_eq!(marked(&mut h), [claude]);
    shots(&mut h, "waiting");

    hook(serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Bash"}));
    waits(&mut h, None);
    assert!(marked(&mut h).is_empty());

    hook(serde_json::json!({"hook_event_name": "Stop"}));
    let mut card = Card::new(
        CardKind::Decision,
        "Add the backoff now?",
        kiln_core::session::workspace_key_of(&ws),
    );
    card.session = Some(kiln_core::session::SessionId::parse(&session).expect("session ID"));
    let store = CardStore::new(h.dirs.cards_file());
    store.append_created(&card).expect("card");
    waits(&mut h, Some(WaitingFor::Decision));
    store.put_aside(&card.id, true).expect("put aside");
    waits(&mut h, None);
    h.finish();
}
