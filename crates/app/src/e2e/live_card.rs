//! The live Session card with a fake Claude: its transcript and hook events written by hand.

use std::cell::RefCell;
use std::process::Command;

use gpui_component::{Theme, ThemeMode};
use kiln_core::cards::CardStore;
use kiln_core::clock::Phase;
use kiln_core::events::append_line;
use kiln_core::live::CardState;
use kiln_core::result::result_card;
use kiln_core::settings::Settings;
use kiln_core::time::OffsetDateTime;
use kiln_core::time::format_description::well_known::Rfc3339;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{
    active, area, fake_claude, hook_beside_this_test, wait_agent, wait_greeting,
};
use crate::cards_model::{CardFilter, PanelTarget};
use crate::cards_panel::CardCmd;
use crate::session_bar::{Launch, SESSION_CARD};

fn now() -> String {
    OffsetDateTime::now_utc().format(&Rfc3339).expect("a time")
}

fn shots(h: &mut Harness, name: &str) {
    h.screenshot_pending(name);
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending(&format!("{name}-light"));
    h.update(|window, cx| Theme::change(ThemeMode::Dark, Some(window), cx));
    h.settle();
}

/// At `let own = …`: The usage line comes with a later poll than the card.
#[test]
fn the_card_follows_a_session_and_a_shell_has_none() {
    hook_beside_this_test();
    let mut h = Harness::sized("live-card", 900.0);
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
    let repo = h.neutral().join("repo");
    std::fs::create_dir_all(&repo).expect("repo");
    // One left by an earlier run would be in the Session's start snapshot, so not a change.
    let _ = std::fs::remove_file(repo.join("limit.rs"));
    for args in [
        &["init", "-q"][..],
        &["commit", "-q", "--allow-empty", "-m", "start"][..],
    ] {
        let done = Command::new("git")
            .current_dir(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .expect("git");
        assert!(done.status.success(), "git {args:?}: {done:?}");
    }
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
            a.set_cwd(repo.clone());
        });
    });
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    let ticker = window.read_with(&h.cx, |w, _| w.ticker().clone());
    let live = panel.read_with(&h.cx, |p, _| p.live().clone());
    let bar = h
        .view
        .read_with(&h.cx, |v, _| v.session_bar().cloned())
        .expect("Session bar");

    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.start(MAIN_WINDOW, Launch::Shell, None, cx));
    });
    h.wait_for("the shell", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW).is_some())
    });
    let (shell, _) = active(&mut h, &area);
    assert!(
        bar.update(&mut h.cx, |b, cx| b.card_terminals(cx))
            .is_empty()
    );
    assert!(!ticker.read_with(&h.cx, |t, cx| t.has_session_button(cx)));

    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.start(MAIN_WINDOW, Launch::Claude, None, cx));
    });
    h.wait_for("the Session's tab", |h| {
        area.read_with(&h.cx, |a, _| {
            a.active_terminal(MAIN_WINDOW).is_some_and(|t| t != shell)
        })
    });
    let (claude, t) = active(&mut h, &area);
    wait_agent(&mut h, &t);
    wait_greeting(&mut h, &t);
    h.wait_for("the Session's chip", |h| {
        area.read_with(&h.cx, |a, _| a.chips().len() == 1)
    });
    let session = area.read_with(&h.cx, |a, _| {
        a.session_in(claude).expect("a Session").id.clone()
    });
    assert_eq!(
        bar.update(&mut h.cx, |b, cx| b.card_terminals(cx)),
        [claude]
    );
    assert!(ticker.read_with(&h.cx, |t, cx| t.has_session_button(cx)));

    let folder = repo.display().to_string().replace('\\', "/");
    let dirs = h.dirs.clone();
    let transcript = h.neutral().join("transcript.jsonl");
    let hook = |mut payload: serde_json::Value| {
        payload["cwd"] = serde_json::json!(folder);
        let line = serde_json::json!({"v": 1, "ts": now(), "session": session, "payload": payload});
        let log = dirs.events_dir().join(format!("{session}.jsonl"));
        append_line(&log, &format!("{line}\n")).expect("event log");
    };
    hook(serde_json::json!({"hook_event_name": "UserPromptSubmit",
        "prompt": "Limit the sign-in attempts", "transcript_path": transcript}));
    let said = serde_json::json!({"type": "assistant", "timestamp": now(),
        "message": {"role": "assistant",
            "content": [{"type": "text", "text": "The limit belongs next to the password check."}]}});
    append_line(&transcript, &format!("{said}\n")).expect("transcript");
    std::fs::write(repo.join("limit.rs"), "pub const LIMIT: u32 = 3;\n").expect("a file");
    let command = serde_json::json!({"command": "cargo test", "description": "Run the tests"});
    hook(
        serde_json::json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
        "tool_use_id": "1", "tool_input": command}),
    );

    h.cx.update(|cx| {
        window.update(cx, |_, cx| cx.notify());
    });
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            p.toggle_session(session.clone(), SESSION_CARD, None, window, pcx);
        });
    });
    let card = |h: &Harness| live.read_with(&h.cx, |l, cx| l.open_card(cx));
    let seen = RefCell::new(String::new());
    h.wait_for_or(
        "what it does",
        |h| {
            let card = card(h);
            *seen.borrow_mut() = card.as_ref().map_or_else(
                || "no card".to_owned(),
                |c| {
                    format!(
                        "asked {:?}, why empty {}, doing {}, changed files {}",
                        c.live.asked,
                        c.live.why.is_empty(),
                        c.live.doing.is_some(),
                        c.changed.len()
                    )
                },
            );
            card.is_some_and(|c| {
                c.live.asked.as_deref() == Some("Limit the sign-in attempts")
                    && !c.live.why.is_empty()
                    && c.live.doing.is_some()
                    && !c.changed.is_empty()
            })
        },
        || format!(": {}", seen.borrow()),
    );
    assert_eq!(
        live.read_with(&h.cx, |l, cx| l.headers(cx)),
        ["Session 2 \u{b7} Working"]
    );
    let own = crate::usage_line::Subject::Session(session.clone());
    h.wait_for("its usage", |h| {
        area.read_with(&h.cx, |a, _| a.usage_totals().contains_key(&own))
    });
    shots(&mut h, "live-card-working");

    hook(
        serde_json::json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash",
        "tool_input": {"command": "cargo test"}}),
    );
    hook(serde_json::json!({"hook_event_name": "Notification",
        "notification_type": "permission_prompt", "message": "needs permission"}));
    h.wait_for("the permission", |h| {
        card(h).is_some_and(|c| {
            c.state == CardState::Waiting && c.clock.is_some_and(|k| k.phase == Phase::Waiting)
        })
    });
    shots(&mut h, "live-card-waiting");

    hook(serde_json::json!({"hook_event_name": "Stop",
        "last_assistant_message": "Sign-in now stops after **three** attempts."}));
    h.wait_for("the finish", |h| {
        card(h).is_some_and(|c| c.live.finished.is_some() && c.state == CardState::Idle)
    });
    shots(&mut h, "live-card-finished");

    let card = area.read_with(&h.cx, |a, _| {
        let record = a.sessions().iter().find(|r| r.id == session);
        result_card(record.expect("the record"), None, "1 file changed")
    });
    CardStore::new(h.dirs.cards_file())
        .append_created(&card)
        .expect("card");
    h.wait_for("the result card", |h| {
        area.read_with(&h.cx, |a, _| a.cards().len() == 1)
    });
    h.cx.update(|cx| {
        panel.update(cx, |p, pcx| p.set_filter(CardFilter::All, pcx));
    });
    h.settle();
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| p.focus_card(&card.id, window, pcx));
    });
    h.settle();
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            p.on_card(CardCmd::ShowSession(session.clone()), window, pcx);
        });
    });
    h.settle();
    assert!(panel.read_with(&h.cx, |p, cx| p.showing(PanelTarget::Sessions, cx)));
    h.press("escape");
    assert!(
        !panel.read_with(&h.cx, |p, cx| p.is_open(cx)),
        "Esc closes it"
    );
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            p.toggle_session(session.clone(), SESSION_CARD, None, window, pcx);
        });
    });

    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            p.toggle_session(session.clone(), SESSION_CARD, None, window, pcx);
        });
    });
    assert!(!panel.read_with(&h.cx, |p, cx| p.is_open(cx)));
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            let at = Some(gpui::point(gpui::px(120.0), gpui::px(120.0)));
            p.toggle_session(session.clone(), SESSION_CARD, at, window, pcx);
        });
    });
    h.settle();
    assert!(panel.read_with(&h.cx, |p, cx| p.is_open(cx)));
    h.finish();
}
