//! Usage per Ticket with a fake Claude: its transcript and hook events written by hand, and
//! the count of a running Session going up on its card and its Ticket.

use std::process::Command;

use kiln_core::events::append_line;
use kiln_core::session::Binding;
use kiln_core::settings::Settings;
use kiln_core::time::OffsetDateTime;
use kiln_core::time::format_description::well_known::Rfc3339;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{area, fake_claude, hook_beside_this_test};
use crate::session_bar::SESSION_CARD;
use crate::usage_line::{Subject, wording};

fn now() -> String {
    OffsetDateTime::now_utc().format(&Rfc3339).expect("a time")
}

/// At `h.update(|window, cx|`: With the panel closed only the Ticket detail is on screen.
#[test]
fn a_running_sessions_count_goes_up_on_its_card_and_its_ticket() {
    hook_beside_this_test();
    let mut h = Harness::sized("ticket-usage", 900.0);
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
    let ticket = std::fs::read_dir(ws.tickets_dir())
        .expect("tickets")
        .filter_map(|e| {
            let path = e.ok()?.path();
            (path.extension()? == "md").then(|| path.file_stem()?.to_str().map(str::to_owned))?
        })
        .next()
        .expect("a Ticket file");
    h.cx.update(|cx| sidebar.update(cx, |s, cx| s.open_detail(&ticket, cx)));

    let area = area(&mut h);
    let fake = fake_claude(&h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        tickets_enabled: true,
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let repo = h.neutral().join("repo");
    std::fs::create_dir_all(&repo).expect("repo");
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
            a.set_context(ws.clone(), settings);
            a.set_cwd(repo.clone());
        });
    });
    let id = ticket.clone();
    let session =
        h.cx.update(|cx| {
            area.update(cx, |a, cx| {
                a.start_session(MAIN_WINDOW, Binding::Ticket(id), cx)
            })
        })
        .expect("a Session")
        .to_string();
    h.wait_for("the Session", |h| {
        area.read_with(&h.cx, |a, _| a.sessions().iter().any(|r| r.id == session))
    });

    let folder = repo.display().to_string().replace('\\', "/");
    let transcript = h.neutral().join("usage-transcript.jsonl");
    let _ = std::fs::remove_file(&transcript);
    let said = |id: &str, input: u64| {
        let line = serde_json::json!({"type": "assistant", "timestamp": now(),
            "requestId": id,
            "message": {"id": id, "role": "assistant", "model": "claude-opus-5-6",
                "usage": {"input_tokens": input, "output_tokens": 0}}});
        append_line(&transcript, &format!("{line}\n")).expect("transcript");
    };
    said("one", 2_000);
    let prompt = serde_json::json!({"v": 1, "ts": now(), "session": session, "payload":
        {"hook_event_name": "UserPromptSubmit", "prompt": "Go", "cwd": folder,
         "transcript_path": transcript}});
    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    append_line(&log, &format!("{prompt}\n")).expect("event log");

    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            p.toggle_session(session.clone(), SESSION_CARD, None, window, pcx);
        });
    });
    let own = Subject::Session(session.clone());
    let of_ticket = Subject::Ticket(ticket.clone());
    let lines = |h: &Harness| {
        area.read_with(&h.cx, |a, _| {
            [&own, &of_ticket].map(|s| a.usage_totals().get(s).map(|t| wording(s, t)))
        })
    };
    let both = |n: &str| {
        [
            Some(format!("{n} tokens")),
            Some(format!("{n} tokens \u{b7} 1 Session")),
        ]
    };
    h.wait_for("the counts", |h| lines(h) == both("2k"));
    said("two", 3_000);
    h.wait_for("the counts to go up", |h| lines(h) == both("5k"));

    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            p.toggle_session(session.clone(), SESSION_CARD, None, window, pcx);
        });
    });
    said("three", 1_000);
    h.wait_for("the Ticket alone", |h| {
        lines(h) == [None, Some("6k tokens \u{b7} 1 Session".to_owned())]
    });
    h.finish();
}
