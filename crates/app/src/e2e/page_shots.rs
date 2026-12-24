//! Before and after pictures on the Session card (42.2), with pictures written by hand.

use std::path::Path;
use std::process::Command;

use gpui_component::{Theme, ThemeMode};
use image::{Rgb, RgbImage};
use kiln_core::events::append_line;
use kiln_core::settings::Settings;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{
    active, area, fake_claude, hook_beside_this_test, wait_agent, wait_greeting,
};
use crate::session_bar::{Launch, SESSION_CARD};

/// A page of 800 by 600 with one button.
fn picture(path: &Path, button: [u8; 3], width: u32) {
    let image = RgbImage::from_fn(800, 600, |x, y| {
        let on = (80..80 + width).contains(&x) && (80..180).contains(&y);
        Rgb(if on { button } else { [236, 236, 240] })
    });
    image.save(path).expect("a picture");
}

fn shots(h: &mut Harness, name: &str) {
    h.screenshot_pending(name);
    h.update(|window, cx| Theme::change(ThemeMode::Light, Some(window), cx));
    h.settle();
    h.screenshot_pending(&format!("{name}-light"));
    h.update(|window, cx| Theme::change(ThemeMode::Dark, Some(window), cx));
    h.settle();
}

/// At `h.settle();`: The pictures are decoded off the UI thread.
///
/// At `let pages: Vec<_> = (0..7)`: Past five pages the rest are folded, and their pictures are not
/// decoded until unfolded.
///
/// At `h.cx.update(|cx| live.update(cx, |l, cx| …`: Leaving the view gives the pictures back.
#[test]
fn a_session_card_shows_its_pages_before_and_after() {
    hook_beside_this_test();
    let mut h = Harness::sized("page-shots", 900.0);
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
    let done = Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q"])
        .output()
        .expect("git");
    assert!(done.status.success(), "git init: {done:?}");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
            a.set_cwd(repo.clone());
            a.start(MAIN_WINDOW, Launch::Claude, None, cx);
        });
    });
    h.wait_for("the Session's tab", |h| {
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW).is_some())
    });
    let (claude, terminal) = active(&mut h, &area);
    wait_agent(&mut h, &terminal);
    wait_greeting(&mut h, &terminal);
    h.wait_for("the Session's chip", |h| {
        area.read_with(&h.cx, |a, _| a.chips().len() == 1)
    });
    let session = area.read_with(&h.cx, |a, _| {
        a.session_in(claude).expect("a Session").id.clone()
    });
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    let live = panel.read_with(&h.cx, |p, _| p.live().clone());
    h.update(|window, cx| {
        panel.update(cx, |p, pcx| {
            p.toggle_session(session.clone(), SESSION_CARD, None, window, pcx);
        });
    });
    h.settle();

    let edit = serde_json::json!({"v": 1, "ts": "2026-12-01T10:02:00Z", "session": session,
        "payload": {"hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_use_id": "1",
            "cwd": repo.display().to_string().replace('\\', "/"),
            "tool_input": {"file_path": "button.css"}}});
    let log = h.dirs.events_dir().join(format!("{session}.jsonl"));
    append_line(&log, &format!("{edit}\n")).expect("event log");
    let folder = h.dirs.page_shots_dir(&session);
    std::fs::create_dir_all(&folder).expect("page shots");
    picture(&folder.join("a.png"), [40, 100, 220], 200);
    picture(&folder.join("b.png"), [30, 150, 80], 320);
    picture(&folder.join("c.png"), [200, 90, 40], 260);
    let shot = |file: &str, at: &str| serde_json::json!({"file": file, "ts": format!("2026-12-01T{at}:00Z"), "bytes": 1});
    let index = serde_json::json!({"version": 1, "pages": [
        {"url": "http://localhost:3000/sign-in", "width": 800, "height": 600,
            "first": shot("a.png", "10:00"), "latest": shot("b.png", "10:05")},
        {"url": "http://localhost:3000/help", "width": 800, "height": 600,
            "first": shot("c.png", "10:06")},
    ]});
    std::fs::write(folder.join("index.json"), index.to_string()).expect("index");
    h.cx.update(|cx| area.update(cx, |a, cx| a.page_shot_kept(cx)));
    h.wait_for("the pages", |h| {
        live.read_with(&h.cx, |l, _| l.page_keys(&session).len() == 2)
    });
    h.settle();
    shots(&mut h, "page-shots-small");

    let first = live.read_with(&h.cx, |l, _| l.page_keys(&session).remove(0));
    h.cx.update(|cx| live.update(cx, |l, cx| l.toggle_page(&first, cx)));
    h.settle();
    shots(&mut h, "page-shots-grown");

    let pages: Vec<_> = (0..7)
        .map(|n| {
            let file = format!("fold-{n}.png");
            picture(&folder.join(&file), [40, 100, 220], 200);
            serde_json::json!({"url": format!("http://localhost:3000/{n}"), "width": 800,
                "height": 600, "first": shot(&file, "10:00"),
                "latest": shot("b.png", "10:05")})
        })
        .collect();
    let index = serde_json::json!({"version": 1, "pages": pages});
    std::fs::write(folder.join("index.json"), index.to_string()).expect("index");
    h.cx.update(|cx| area.update(cx, |a, cx| a.page_shot_kept(cx)));
    h.wait_for("seven pages", |h| {
        live.read_with(&h.cx, |l, _| l.page_keys(&session).len() == 7)
    });
    h.settle();
    let cached = |h: &mut Harness, n: u32| {
        let path = folder.join(format!("fold-{n}.png"));
        h.cx.update(|cx| crate::image_view::is_cached(&path, cx))
    };
    assert!(cached(&mut h, 4));
    assert!(!cached(&mut h, 5) && !cached(&mut h, 6));
    h.cx.update(|cx| live.update(cx, |l, cx| l.toggle_pages_fold(&session, cx)));
    h.settle();
    assert!(cached(&mut h, 6));
    h.cx.update(|cx| live.update(cx, |l, cx| l.set_active(false, cx)));
    assert!(!cached(&mut h, 4) && !cached(&mut h, 6));
    h.finish();
}
