//! Warnings with two fake Claude Sessions on one file, their hook events written by hand.

use std::path::Path;
use std::process::Command;

use kiln_core::events::append_line;
use kiln_core::inbox::Inbox;
use kiln_core::settings::Settings;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::sessions::{
    active, area, fake_claude, hook_beside_this_test, wait_agent, wait_greeting,
};
use super::{Harness, LOADED_TIMEOUT};
use crate::popups_model::Popup;
use crate::session_bar::Launch;

fn git(repo: &Path, args: &[&str]) {
    let done = Command::new("git")
        .current_dir(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git");
    assert!(done.status.success(), "git {args:?}: {done:?}");
}

/// At `h.wait_for("the other Session named", |h|`: Session 2 is in front: the other one's command
/// shows on its entry.
///
/// At `assert!(!feed.read_with(&h.cx, |f, _| …`: Warnings come up by themselves, without the log
/// being opened.
#[test]
fn two_sessions_on_one_file_name_each_other() {
    hook_beside_this_test();
    let mut h = Harness::sized("warnings", 900.0);
    h.limit = LOADED_TIMEOUT;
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
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    std::fs::write(repo.join("a.rs"), "fn a() {}\n").expect("a file");
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
            a.set_cwd(repo.clone());
        });
    });
    let mut terminals = Vec::new();
    for n in 1..=2 {
        h.cx.update(|cx| {
            area.update(cx, |a, cx| a.start(MAIN_WINDOW, Launch::Claude, None, cx));
        });
        h.wait_for("the Session's tab", |h| {
            area.read_with(&h.cx, |a, _| {
                a.active_terminal(MAIN_WINDOW)
                    .is_some_and(|t| !terminals.contains(&t))
            })
        });
        let (id, t) = active(&mut h, &area);
        wait_agent(&mut h, &t);
        wait_greeting(&mut h, &t);
        h.wait_for("the Session's chip", |h| {
            area.read_with(&h.cx, |a, _| a.chips().len() == n)
        });
        terminals.push(id);
    }
    let sessions: Vec<String> = area.read_with(&h.cx, |a, _| {
        terminals
            .iter()
            .map(|t| a.session_in(*t).expect("a Session").id.clone())
            .collect()
    });

    let folder = repo.display().to_string().replace('\\', "/");
    let dirs = h.dirs.clone();
    let hook = |session: &str, mut payload: serde_json::Value| {
        let ts = OffsetDateTime::now_utc()
            .format(&kiln_core::time::format_description::well_known::Rfc3339)
            .expect("a time");
        payload["cwd"] = serde_json::json!(folder);
        let line = serde_json::json!({"v": 1, "ts": ts, "session": session, "payload": payload});
        let log = dirs.events_dir().join(format!("{session}.jsonl"));
        append_line(&log, &format!("{line}\n")).expect("event log");
    };
    for session in &sessions {
        hook(
            session,
            serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
            "tool_input": {"file_path": format!("{folder}/a.rs")}}),
        );
    }
    let command = serde_json::json!({"command": "git reset --hard"});
    for event in ["PreToolUse", "PostToolUse"] {
        hook(
            &sessions[0],
            serde_json::json!({"hook_event_name": event, "tool_name": "Bash",
            "tool_use_id": "1", "tool_input": command}),
        );
    }

    let popups = area.read_with(&h.cx, |a, _| a.popups().clone());
    let popped = |h: &Harness| popups.read_with(&h.cx, |p, _| p.shown());
    let says = |shown: &[Popup], words: &str| shown.iter().any(|p| p.text.contains(words));
    let kept = |h: &Harness, words: &str| {
        area.read_with(&h.cx, |a, _| {
            a.inbox().iter().any(|e| e.text.contains(words))
        })
    };
    h.wait_for("the other Session named", |h| {
        says(&popped(h), "Session 1 also changed a.rs")
    });
    h.wait_for("the command of the Session behind", |h| {
        kept(h, "Ran `git reset --hard`")
    });
    // Raised behind: counted, and no pop-up, also once its Session is in front.
    assert!(!says(&popped(&h), "Ran `git reset"));
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.show_numbered(MAIN_WINDOW, terminals[0], cx));
    });
    h.settle();
    assert!(!says(&popped(&h), "Ran `git reset"));
    assert!(area.read_with(&h.cx, |a, _| {
        a.unseen_warnings(&sessions[0])
            .iter()
            .any(|w| w.command == "git reset --hard")
    }));
    let count = area.read_with(&h.cx, |a, _| a.inbox().len());
    assert!(area.read_with(&h.cx, |a, _| {
        a.ticker_items()
            .iter()
            .any(|i| i.text == format!("{count} unseen"))
    }));

    h.cx.update(|cx| {
        h.view.update(cx, |v, cx| v.toggle_diff_panel(cx));
    });
    let panel = h
        .view
        .read_with(&h.cx, |v, _| v.diff_panel().cloned())
        .expect("diff sidebar");
    h.wait_for("the sidebar's words", |h| {
        panel.read_with(&h.cx, |p, cx| {
            p.repos()
                .iter()
                .any(|r| p.also(r, "a.rs", cx).as_deref() == Some("also Session 2"))
        })
    });
    h.screenshot_pending("warnings");

    // A restart: what was unseen still is.
    let after = Inbox::load(h.dirs.inbox_file(), OffsetDateTime::now_utc());
    assert_eq!(after.entries().len(), count);

    h.cx.update(|cx| area.update(cx, |a, cx| a.mark_all_seen(cx)));
    h.settle();
    assert!(popped(&h).is_empty());
    assert!(area.read_with(&h.cx, |a, _| a.inbox().is_empty()));
    assert!(area.read_with(&h.cx, |a, _| a.unseen_warnings(&sessions[0]).is_empty()));
    h.finish();
}

#[test]
fn a_failed_save_is_kept_once_and_a_result_is_not() {
    let mut h = Harness::sized("messages", 900.0);
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_error("Could not save settings: no".into(), cx);
            a.set_error("Could not save settings: no".into(), cx);
            a.set_notice("Answered.".into(), cx);
        });
    });
    let popups = area.read_with(&h.cx, |a, _| a.popups().clone());
    assert_eq!(popups.read_with(&h.cx, |p, _| p.shown().len()), 2);
    // "Seen" takes the pop-up and the inbox entry together.
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.set_error("Could not open it: no".into(), cx);
            let id = a.inbox().last().expect("an entry").id.clone();
            a.mark_seen(&id, cx);
        });
    });
    assert_eq!(popups.read_with(&h.cx, |p, _| p.shown().len()), 2);
    assert_eq!(area.read_with(&h.cx, |a, _| a.inbox().len()), 1);
    h.wait_for("the pop-ups to leave", |h| {
        popups.read_with(&h.cx, |p, _| p.is_empty())
    });
    assert_eq!(area.read_with(&h.cx, |a, _| a.inbox().len()), 1);
    let after = Inbox::load(h.dirs.inbox_file(), OffsetDateTime::now_utc());
    assert_eq!(after.entries().len(), 1);
    h.finish();
}
