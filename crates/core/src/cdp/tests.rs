#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::fake::{FakeBrowser, JPEG};
use super::*;
use crate::browser::{self, Browser};

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        // Generous for the real browser on a loaded runner.
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn attached(fake: &FakeBrowser) -> Screencast {
    let cast = Screencast::connect(fake.endpoint.clone());
    fake.until("Target.setDiscoverTargets").unwrap();
    fake.open_page("a", "about:blank");
    let seen = fake.until("Page.startScreencast").unwrap();
    let start = seen.last().unwrap();
    assert_eq!(start["sessionId"], "s-a");
    assert_eq!(start["params"]["format"], "jpeg");
    cast
}

#[test]
fn frames_are_kept_acked_and_replaced() {
    let fake = FakeBrowser::start().unwrap();
    let cast = attached(&fake);
    wait_until("live", || cast.status() == Status::Live);
    assert_eq!(cast.url(), "about:blank");
    fake.frame("a", 7, JPEG);
    let ack = fake.until("Page.screencastFrameAck").unwrap();
    assert_eq!(ack.last().unwrap()["params"]["sessionId"], 7);
    assert_eq!(ack.last().unwrap()["sessionId"], "s-a");
    let first = cast.latest().unwrap();
    assert_eq!(first.jpeg, FakeBrowser::jpeg());
    fake.frame("a", 8, JPEG);
    wait_until("second frame", || cast.latest().unwrap().seq > first.seq);
}

#[test]
fn a_bad_frame_is_acked_but_not_shown_and_a_foreign_one_ignored() {
    let fake = FakeBrowser::start().unwrap();
    let cast = attached(&fake);
    fake.frame("other", 1, JPEG);
    fake.send_raw("not json".into());
    fake.frame("a", 2, "aGVsbG8=");
    let ack = fake.until("Page.screencastFrameAck").unwrap();
    assert_eq!(ack.last().unwrap()["params"]["sessionId"], 2);
    assert!(cast.latest().is_none());
}

#[test]
fn the_newest_page_is_followed() {
    let fake = FakeBrowser::start().unwrap();
    let cast = attached(&fake);
    fake.open_page("b", "http://b/");
    let seen = fake.until("Page.startScreencast").unwrap();
    assert_eq!(seen.last().unwrap()["sessionId"], "s-b");
    let methods: Vec<&str> = seen.iter().filter_map(|v| v["method"].as_str()).collect();
    assert!(methods.contains(&"Page.stopScreencast"));
    assert!(methods.contains(&"Target.detachFromTarget"));
    wait_until("url", || cast.url() == "http://b/");
    fake.close_page("b");
    let seen = fake.until("Page.startScreencast").unwrap();
    assert_eq!(seen.last().unwrap()["sessionId"], "s-a");
}

#[test]
fn input_goes_to_the_page_and_pause_and_drop_stop_the_screencast() {
    let fake = FakeBrowser::start().unwrap();
    let cast = attached(&fake);
    wait_until("live", || cast.status() == Status::Live);
    cast.send(InputState::default().key_down("a", Some("a"), Modifiers::default(), false, false));
    let seen = fake.until("Input.dispatchKeyEvent").unwrap();
    assert_eq!(seen.last().unwrap()["sessionId"], "s-a");
    assert_eq!(seen.last().unwrap()["params"]["text"], "a");
    cast.set_paused(true);
    fake.until("Page.stopScreencast").unwrap();
    cast.set_paused(false);
    fake.until("Page.startScreencast").unwrap();
    let wake = cast.wake();
    drop(cast);
    fake.until("Page.stopScreencast").unwrap();
    wait_until("thread alive", || {
        matches!(wake.try_recv(), Err(flume::TryRecvError::Disconnected))
    });
}

#[test]
fn an_oversized_message_ends_the_connection() {
    let fake = FakeBrowser::start().unwrap();
    let cast = attached(&fake);
    fake.send_raw("x".repeat(MAX_MESSAGE + 1));
    wait_until(
        "still connected",
        || matches!(cast.status(), Status::Ended(why) if why.contains("too large")),
    );
}

#[test]
fn a_browser_that_is_gone_ends_the_screencast() {
    let fake = FakeBrowser::start().unwrap();
    let cast = attached(&fake);
    drop(fake);
    wait_until("still connected", || {
        matches!(cast.status(), Status::Ended(_))
    });
}

fn params(commands: &[Command]) -> Vec<&Value> {
    commands.iter().map(|c| &c.params).collect()
}

#[test]
fn keys_carry_modifiers_and_text() {
    let mut input = InputState::default();
    let none = Modifiers::default();
    let shift = Modifiers {
        shift: true,
        ..none
    };
    let ctrl = Modifiers { ctrl: true, ..none };
    let down = input.key_down("a", Some("A"), shift, false, false);
    assert_eq!(down[0].params["text"], "A");
    assert_eq!(down[0].params["code"], "KeyA");
    assert_eq!(down[0].params["modifiers"], 8);
    assert_eq!(input.key_up("a")[0].params["key"], "A");
    assert!(input.key_up("a").is_empty(), "released twice");

    let chord = input.key_down("a", Some("a"), ctrl, false, false);
    assert_eq!(chord[0].params["type"], "rawKeyDown");
    assert!(chord[0].params.get("text").is_none());
    let alt_gr = Modifiers { alt: true, ..ctrl };
    let at = input.key_down("q", Some("@"), alt_gr, false, false);
    assert_eq!(at[0].params["text"], "@");
    assert_eq!(at[0].params["modifiers"], 0);
    let enter = input.key_down("enter", None, none, true, false);
    assert_eq!(enter[0].params["text"], "\r");
    assert_eq!(enter[0].params["autoRepeat"], true);
    assert_eq!(
        input.key_down("left", None, none, false, false)[0].params["key"],
        "ArrowLeft"
    );
    assert_eq!(
        input.key_down("space", None, none, false, false)[0].params["text"],
        " "
    );
    let meta = Modifiers { meta: true, ..none };
    let all = input.key_down("a", None, meta, false, true);
    assert_eq!(all[0].params["commands"], json!(["selectAll"]));
    assert!(
        input
            .key_down("unknown", None, none, false, false)
            .is_empty()
    );
}

#[test]
fn release_all_lifts_everything_once() {
    let mut input = InputState::default();
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    assert_eq!(input.modifiers_changed(shift)[0].params["key"], "Shift");
    input.key_down("x", Some("X"), shift, false, false);
    input.mouse_down(Button::Left, (3.0, 4.0), shift, 1);
    let drag = input.mouse_move((5.0, 6.0), shift);
    assert_eq!(drag[0].params["button"], "left");
    assert_eq!(drag[0].params["buttons"], 1);
    assert!(input.is_holding());
    let up = input.release_all();
    let kinds: Vec<&str> = params(&up)
        .iter()
        .filter_map(|p| p["type"].as_str())
        .collect();
    assert_eq!(kinds, ["mouseReleased", "keyUp", "keyUp"]);
    assert!(!input.is_holding());
    assert!(input.release_all().is_empty());
    assert!(
        input
            .mouse_up(Button::Left, (0.0, 0.0), shift, 1)
            .is_empty()
    );
}

#[test]
fn paste_is_capped_on_a_character_boundary() {
    let long = "é".repeat(input::MAX_PASTE);
    let sent = InputState::insert_text(&long);
    let text = sent[0].params["text"].as_str().unwrap();
    assert!(text.len() <= input::MAX_PASTE && !text.is_empty());
    assert!(InputState::insert_text("").is_empty());
}

#[test]
fn points_map_through_the_letterbox() {
    let meta = FrameMeta {
        device_width: 800.0,
        device_height: 600.0,
    };
    // A wide panel pillarboxes the 4:3 page: 400x300 drawn at x = 300.
    assert_eq!(
        contain_rect(1000.0, 300.0, 800.0, 600.0),
        (300.0, 0.0, 400.0, 300.0)
    );
    assert_eq!(
        to_page(500.0, 150.0, 1000.0, 300.0, &meta),
        Some((400.0, 300.0))
    );
    assert_eq!(
        to_page(0.0, 999.0, 1000.0, 300.0, &meta),
        Some((0.0, 600.0))
    );
    assert_eq!(to_page(1.0, 1.0, 0.0, 300.0, &meta), None);
}

#[test]
fn an_installed_browser_streams_a_frame() {
    let Some(exe) = browser::find_browser() else {
        eprintln!(
            "skipped: no Chrome, Edge or Chromium (set {})",
            browser::ENV_BROWSER
        );
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let chrome = Browser::launch(&exe, &tmp.path().join("browser"), false).unwrap();
    let cast = Screencast::connect(chrome.cdp_endpoint());
    wait_until("no page", || cast.status() == Status::Live);
    // A change on screen guarantees a frame.
    cast.send(vec![Command {
        method: "Page.navigate",
        params: json!({ "url": "data:text/html,<body style='background:red'>hi" }),
    }]);
    wait_until("no frame", || cast.latest().is_some());
    chrome.kill();
    wait_until("still connected", || {
        matches!(cast.status(), Status::Ended(_))
    });
}

#[test]
fn blank_and_new_tab_pages_are_not_content() {
    for url in [
        "",
        "about:blank",
        "about:newtab",
        "chrome://newtab/",
        "chrome://new-tab-page/",
        "edge://newtab/",
        "devtools://devtools/x",
    ] {
        assert!(!is_content(url), "{url}");
    }
    for url in [
        "http://localhost:3000/",
        "https://a/",
        "file:///x.html",
        "data:text/html,x",
    ] {
        assert!(is_content(url), "{url}");
    }
}

#[test]
fn a_page_watch_reports_content_coming_and_going() {
    let fake = FakeBrowser::start().unwrap();
    let watch = PageWatch::connect(fake.endpoint.clone());
    let changes = watch.changes();
    let next = || changes.recv_timeout(Duration::from_secs(10)).unwrap();
    fake.until("Target.setDiscoverTargets").unwrap();
    fake.open_page("a", "about:blank");
    fake.open_page("b", "http://b/");
    assert!(next());
    fake.open_page("c", "http://c/");
    fake.close_page("b");
    fake.close_page("c");
    assert!(!next());
    assert!(changes.is_empty());
}
