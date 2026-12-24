//! The timeline of a Ticket with two Sessions over three days, their event logs written by hand.

use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::time::OffsetDateTime;
use serde_json::{Value, json};

use super::Harness;
use super::sessions::area;
use crate::cards_model::PanelTarget;

const A: &str = "0000aaaaaaaa00000001";
const B: &str = "0000bbbbbbbb00000002";
const C: &str = "0000cccccccc00000003";
const DAY: i64 = 86_400;
/// 2027-01-15, 08:00 UTC.
const START: i64 = 1_800_000_000;

fn at(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(START + secs).expect("a time")
}

/// At `h.cx.update(|cx| timeline.update(cx, |t, cx| …`: Closed and opened again, it reads afresh
/// instead of showing an empty list.
///
/// At `let view = h.view.clone();`: Nothing is read while the sidebar is collapsed.
///
/// At `h.cx.advance_clock(std::time::Duration::from_secs( …`: Past the read that was already
/// waiting.
///
/// At `prompt(B, 2 * DAY + 50, "One more");`: A line that comes in later is read while the section
/// stays open.
///
/// At `let area = area(&mut h);`: A Session without a terminal leads to its card.
///
/// At `let shell = h.fake_shell(&repo, &["ready"]);`: An ended Session whose terminal is still open
/// (a newer one may be in it) leads to its card too.
#[test]
fn two_sessions_of_one_ticket_read_as_its_story() {
    let mut h = Harness::sized("timeline", 900.0);
    let ws = h.open_workspace();
    h.enable_tickets();
    let sidebar = h
        .view
        .read_with(&h.cx, |v, _| v.sidebar().cloned())
        .expect("sidebar");
    h.wait_for("the sidebar to load", |h| {
        sidebar.read_with(&h.cx, |s, _| s.loaded())
    });
    h.cx.update(|cx| {
        sidebar.update(cx, |s, cx| s.quick_create("Limit sign-ins", false, cx));
    });
    h.wait_for("the Ticket", |h| {
        sidebar.read_with(&h.cx, |s, _| s.groups().todo.len() == 1 && !s.saving())
    });
    let ticket = sidebar.read_with(&h.cx, |s, _| s.groups().todo[0].id.to_string());

    let repo = h.neutral().join("repo");
    std::fs::create_dir_all(&repo).expect("repo");
    let cwd = repo.display().to_string().replace('\\', "/");
    let events = h.dirs.events_dir();
    std::fs::create_dir_all(&events).expect("events");
    let log = |id: &str, line: String| {
        append_line(&events.join(format!("{id}.jsonl")), &line).expect("event log");
    };
    let started = KilnEvent::SessionStarted {
        binding: Binding::Ticket(ticket.clone()),
        workspace: workspace_key_of(&ws),
        cwd: cwd.clone(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    let ended = KilnEvent::SessionEnded {
        reason: "exit".into(),
    };
    let hook = |id: &str, secs: i64, mut payload: Value| {
        payload["cwd"] = json!(cwd);
        let line = json!({"v": 1, "ts": format_ts(at(secs)), "session": id, "payload": payload});
        log(id, format!("{line}\n"));
    };
    let prompt = |id: &str, secs: i64, text: &str| {
        let payload = json!({"hook_event_name": "UserPromptSubmit", "prompt": text});
        hook(id, secs, payload);
    };
    let test = |id: &str, secs: i64, passed: bool| {
        let input = json!({"command": "cargo test"});
        let pre = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
            "tool_input": input});
        hook(id, secs, pre);
        let post = if passed {
            json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": input,
                "tool_response": {"stdout": "test result: ok. 3 passed; 0 failed", "stderr": ""}})
        } else {
            json!({"hook_event_name": "PostToolUseFailure", "tool_name": "Bash",
                "tool_input": input,
                "error": "Exit code 101\ntest result: FAILED. 2 passed; 1 failed"})
        };
        hook(id, secs + 1, post);
    };

    log(A, kiln_line(A, at(0), &started));
    prompt(A, 10, "Limit sign-ins to five a minute");
    let edit = json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
        "tool_input": {"file_path": format!("{cwd}/src/limit.rs")}, "tool_response": {}});
    hook(A, 20, edit);
    test(A, 30, false);
    log(A, kiln_line(A, at(40), &ended));
    log(B, kiln_line(B, at(2 * DAY), &started));
    prompt(B, 2 * DAY + 10, "Make the failing test pass");
    test(B, 2 * DAY + 20, true);
    log(B, kiln_line(B, at(2 * DAY + 40), &ended));

    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.open_detail(&ticket, cx)));
    let timeline = sidebar
        .read_with(&h.cx, |s, _| s.timeline().cloned())
        .expect("a timeline");
    h.cx.update(|cx| timeline.update(cx, |t, cx| t.set_open(true, cx)));
    let story = [
        "Session ended (exit)",
        "passed: cargo test",
        "Make the failing test pass",
        "Session started",
        "Session ended (exit)",
        "failed: cargo test",
        "edited src/limit.rs",
        "Limit sign-ins to five a minute",
        "Session started",
    ];
    h.wait_for("the story", |h| {
        timeline.read_with(&h.cx, |t, _| t.lines() == story)
    });
    h.screenshot_pending("ticket-timeline");

    h.cx.update(|cx| timeline.update(cx, |t, cx| t.set_open(false, cx)));
    timeline.read_with(&h.cx, |t, _| {
        assert_eq!(t.lines(), story, "kept to collapse")
    });
    h.cx.update(|cx| {
        timeline.update(cx, |t, cx| {
            t.set_open(true, cx);
            assert!(!t.says_nothing_yet());
        });
    });
    h.wait_for("the story again", |h| {
        timeline.read_with(&h.cx, |t, _| t.lines() == story)
    });

    let view = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.set_sidebar_collapsed(true, cx)));
    h.cx.advance_clock(std::time::Duration::from_secs(5));
    h.settle();

    prompt(B, 2 * DAY + 50, "One more");
    for _ in 0..3 {
        h.cx.advance_clock(std::time::Duration::from_secs(5));
        h.settle();
    }
    timeline.read_with(&h.cx, |t, _| assert_eq!(t.lines(), story));
    h.cx.update(|cx| view.update(cx, |v, cx| v.set_sidebar_collapsed(false, cx)));
    h.wait_for("the new line", |h| {
        h.cx.advance_clock(std::time::Duration::from_secs(5));
        timeline.read_with(&h.cx, |t, _| {
            t.lines().first().is_some_and(|l| l == "One more")
        })
    });

    let area = area(&mut h);
    h.wait_for("the Sessions in the index", |h| {
        area.read_with(&h.cx, |a, _| a.sessions().iter().any(|s| s.id == A))
    });
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    h.cx.update(|cx| area.update(cx, |a, cx| a.show_session(A, cx)));
    let id = A.to_string();
    h.wait_for("the Session card", |h| {
        panel.read_with(&h.cx, |p, cx| {
            p.showing(PanelTarget::Sessions, cx) && p.live().read(cx).opened(cx) == Some(id.clone())
        })
    });
    let shell = h.fake_shell(&repo, &["ready"]);
    let own = KilnEvent::SessionStarted {
        binding: Binding::Ticket("kiln-99".into()),
        workspace: workspace_key_of(&ws),
        cwd: cwd.clone(),
        agent: "claude".into(),
        branch: None,
        pid: Some(std::process::id()),
        resumed_from: None,
    };
    log(C, kiln_line(C, at(3 * DAY), &own));
    let attached = KilnEvent::TerminalAttached { terminal: shell.0 };
    log(C, kiln_line(C, at(3 * DAY + 1), &attached));
    log(C, kiln_line(C, at(3 * DAY + 2), &ended));
    h.wait_for("the ended Session in the index", |h| {
        h.cx.advance_clock(std::time::Duration::from_secs(5));
        area.read_with(&h.cx, |a, _| {
            a.session_terminal(C).is_some() && a.living_terminal(C) == Some(None)
        })
    });
    h.cx.update(|cx| area.update(cx, |a, cx| a.show_session(C, cx)));
    h.wait_for("the ended Session's card", |h| {
        panel.read_with(&h.cx, |p, cx| {
            p.live().read(cx).opened(cx).as_deref() == Some(C)
        })
    });
    h.finish();
}
