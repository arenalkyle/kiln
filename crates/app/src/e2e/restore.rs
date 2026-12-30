//! The restore offer through the real app: two splits with a shell and a stand-in Claude, a
//! restart, and a click (ADR-0017).

use std::fs;

use gpui::{AppContext, px, size};
use gpui_component::{Root, Theme, ThemeMode};
use kiln_core::layout::Axis;
use kiln_core::restore::{Node, RestoreFile, SavedTab, TabKind};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::{Settings, Workspace};
use serde_json::json;

use super::Harness;
use super::sessions::{area, click, fake_claude, hook_beside_this_test};
use crate::app::AppView;
use crate::session_bar::Launch;

const CONVERSATION: &str = "1b4e28ba-2fa1-11d2-883f-0016d3cca427";

fn saved(h: &Harness) -> Option<RestoreFile> {
    let text = fs::read_to_string(h.dirs.restore_file()).ok()?;
    serde_json::from_str(&text).ok()
}

/// The sides of the only split of the only window.
fn split(file: &RestoreFile) -> Option<(Axis, f32, SavedTab, SavedTab)> {
    let [window] = file.windows.as_slice() else {
        return None;
    };
    let Node::Split {
        axis,
        ratio,
        first,
        second,
    } = &window.tree
    else {
        return None;
    };
    let only = |node: &Node| match node {
        Node::Pane { tabs, .. } if tabs.len() == 1 => Some(tabs[0].clone()),
        _ => None,
    };
    Some((*axis, *ratio, only(first)?, only(second)?))
}

/// The app again over the same folders, as after a restart.
pub(super) fn restart(h: &mut Harness, ws: Workspace) {
    let dirs = h.dirs.clone();
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    let window =
        h.cx.open_window(size(px(1000.0), px(700.0)), move |window, cx| {
            Theme::change(ThemeMode::Dark, Some(window), cx);
            let view = cx.new(|cx| AppView::new(dirs, window, cx));
            *out.borrow_mut() = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("headless window");
    h.update(|window, _| window.remove_window());
    h.window = window.into();
    h.view = slot.borrow_mut().take().expect("root view");
    let view = h.view.clone();
    h.update(|window, cx| {
        view.update(cx, |v, cx| v.workspace_opened(ws, window, cx));
    });
    h.settle();
}

/// Starts Claude and a shell beside it, records a conversation for the Session, and quits.
pub(super) fn a_run_with_claude_and_a_shell(h: &mut Harness) -> (Workspace, RestoreFile) {
    hook_beside_this_test();
    let ws = h.open_workspace();
    let fake = fake_claude(h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    settings.save_to(&h.dirs).expect("save settings");
    let folder = h.neutral().to_path_buf();
    let first = area(h);
    h.cx.update(|cx| {
        first.update(cx, |a, cx| {
            a.set_context(ws.clone(), settings);
            a.start(MAIN_WINDOW, Launch::Claude, Some(folder), cx);
        });
    });
    h.wait_for("the Session's tab", |h| {
        first.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW).is_some())
    });
    h.cx.update(|cx| first.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the split", |h| {
        first.read_with(&h.cx, |a, _| a.summary().terminals) == 2
    });
    h.cx.update(|cx| first.update(cx, |a, cx| a.set_ratio(MAIN_WINDOW, &[], 0.3, cx)));
    h.wait_for("the saved split", |h| {
        saved(h)
            .as_ref()
            .and_then(split)
            .is_some_and(|s| (s.1 - 0.3).abs() < 0.001)
    });
    let file = saved(h).expect("restore.json");
    let session = split(&file)
        .and_then(|s| s.2.session)
        .expect("the Claude Session");
    let transcript = h.root.join("transcript.jsonl");
    fs::write(&transcript, "").expect("transcript");
    let line = json!({
        "v": 1, "ts": "2026-01-01T10:00:00Z", "session": session,
        "payload": {
            "hook_event_name": "Stop",
            "session_id": CONVERSATION,
            "transcript_path": transcript,
        },
    });
    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    let mut text = fs::read_to_string(&log).expect("event log");
    text.push_str(&format!("{line}\n"));
    fs::write(&log, text).expect("event log");
    h.cx.update(|cx| {
        first.update(cx, |a, cx| {
            a.restore_quit();
            a.close_all(cx);
        });
    });
    h.settle();
    let file = saved(h).expect("restore.json");
    assert!(split(&file).is_some(), "the emptied layout was saved");
    (ws, file)
}

#[test]
fn the_last_sessions_come_back_on_a_click_only() {
    let mut h = Harness::new("restore");
    let (ws, before) = a_run_with_claude_and_a_shell(&mut h);
    restart(&mut h, ws);
    let second = area(&mut h);
    h.wait_for("the offer", |h| {
        second.read_with(&h.cx, |a, _| a.restore_offer().is_some())
    });
    assert_eq!(second.read_with(&h.cx, |a, _| a.summary().terminals), 0);
    let bar = h
        .view
        .read_with(&h.cx, |v, _| v.restore_bar().cloned())
        .expect("restore bar");
    let button = bar.read_with(&h.cx, |b, _| b.button.clone());
    h.wait_for("the button", |_| button.get().size.width > px(0.0));
    click(&mut h, button.get().center());
    h.wait_for("both terminals", |h| {
        second.read_with(&h.cx, |a, _| {
            if let Some(n) = a.notice() {
                panic!("{n}");
            }
            a.restore_offer().is_none() && a.restore_progress().is_none()
        }) && second.read_with(&h.cx, |a, _| a.summary().terminals) == 2
    });
    h.wait_for("the record to go", |h| !h.dirs.restore_last_file().exists());

    let (axis, ratio, claude, shell) = split(&before).expect("the split before");
    h.wait_for("the layout to be saved", |h| {
        saved(h)
            .as_ref()
            .and_then(split)
            .is_some_and(|s| s.2.session != claude.session)
    });
    let after = split(&saved(&h).expect("restore.json")).expect("the split after");
    assert_eq!(after.0, axis);
    assert!((after.1 - ratio).abs() < 0.001);
    assert_eq!((after.2.kind, &after.2.cwd), (TabKind::Claude, &claude.cwd));
    assert_eq!((after.3.kind, &after.3.cwd), (TabKind::Shell, &shell.cwd));

    let session = after.2.session.expect("a new Session");
    let log = fs::read_to_string(h.dirs.events_dir().join(format!("{session}.jsonl")))
        .expect("the new log");
    assert!(log.contains(&format!("\"resumed_from\":\"{CONVERSATION}\"")));

    // Chat on a card of the ended Session: the running one with its conversation is shown, and
    // nothing is resumed a second time, though this run has not chatted before.
    let ended = claude.session.clone().expect("the old Session");
    h.wait_for("the new Session", |h| {
        second.read_with(&h.cx, |a, _| {
            matches!(a.living_terminal(&session), Some(Some(_)))
        })
    });
    let shown =
        h.cx.update(|cx| second.update(cx, |a, cx| a.chat_session(MAIN_WINDOW, Some(&ended), cx)));
    h.wait_for("Chat", |_| !shown.is_empty());
    assert_eq!(shown.try_recv(), Ok(true));
    assert_eq!(second.read_with(&h.cx, |a, _| a.summary().terminals), 2);
}

#[test]
fn what_fails_or_is_cut_short_stays_on_offer() {
    let mut h = Harness::new("restore-fails");
    let (ws, _) = a_run_with_claude_and_a_shell(&mut h);
    restart(&mut h, ws.clone());
    let second = area(&mut h);
    h.wait_for("the offer", |h| {
        second.read_with(&h.cx, |a, _| a.restore_offer().is_some())
    });
    let settings = Settings {
        agent_command: "another-agent".into(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    h.cx.update(|cx| {
        second.update(cx, |a, cx| {
            a.set_context(ws, settings);
            a.restore_run(&[0, 1].into(), cx);
        });
    });
    h.wait_for("the Claude item to be offered again", |h| {
        second.read_with(&h.cx, |a, _| {
            a.restore_progress().is_none() && a.restore_offer().is_some_and(|o| o.items.len() == 1)
        })
    });
    h.wait_for("the record of it", |h| {
        fs::read_to_string(h.dirs.restore_last_file())
            .is_ok_and(|t| t.contains("\"claude\"") && !t.contains("\"shell\""))
    });

    h.cx.update(|cx| {
        second.update(cx, |a, cx| {
            a.restore_run(&[0].into(), cx);
            a.restore_quit();
        });
    });
    assert!(h.dirs.restore_last_file().exists());
}

#[test]
fn closing_the_offer_drops_it_for_good() {
    let mut h = Harness::new("restore-close");
    let (ws, _) = a_run_with_claude_and_a_shell(&mut h);
    restart(&mut h, ws);
    let second = area(&mut h);
    h.wait_for("the offer", |h| {
        second.read_with(&h.cx, |a, _| a.restore_offer().is_some())
    });
    assert!(h.dirs.restore_last_file().exists());
    h.cx.update(|cx| second.update(cx, |a, cx| a.restore_dismiss(cx)));
    h.wait_for("the record to go", |h| !h.dirs.restore_last_file().exists());
    assert_eq!(second.read_with(&h.cx, |a, _| a.summary().terminals), 0);
}
