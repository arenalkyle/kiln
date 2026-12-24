//! "Continue fresh" on a Claude Session with a large context.

use kiln_core::fresh::Reason;
use kiln_core::session::Binding;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{active, area, screen_rows};
use super::status_bar::claude_with_usage;

fn now() -> String {
    OffsetDateTime::now_utc()
        .format(&kiln_core::time::format_description::well_known::Rfc3339)
        .expect("a time")
}

fn hook(h: &Harness, session: &str, payload: &str) {
    use std::io::Write as _;
    let dir = h.dirs.events_dir();
    std::fs::create_dir_all(&dir).expect("events dir");
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{session}.jsonl")))
        .expect("event log");
    writeln!(
        log,
        r#"{{"v":1,"ts":"{}","session":"{session}","payload":{payload}}}"#,
        now()
    )
    .expect("an event");
}

fn report(h: &Harness, session: &str, tokens: u64) {
    let payload = format!(
        r#"{{"model":{{"id":"claude-opus-5-6"}},"context_window":{{"used_percentage":90,"current_usage":{{"input_tokens":{tokens}}}}}}}"#
    );
    let line = format!(
        r#"{{"v":1,"ts":"{}","session":"{session}","payload":{payload}}}"#,
        now()
    );
    let path = h.dirs.statusline_dir().join(format!("{session}.json"));
    std::fs::write(path, line).expect("a snapshot");
}

#[test]
fn a_large_idle_session_is_continued_beside_it_with_the_message_unsent() {
    let binding = Binding::External {
        id: "EXT-1".to_owned(),
        url: "https://example.com/1".to_owned(),
    };
    let (mut h, _ticker) = claude_with_usage("fresh", 1600.0, binding);
    let area = area(&mut h);
    let old = area.read_with(&h.cx, |a, _| a.chips()[0].session.clone());
    hook(
        &h,
        &old,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"Fix the parser"}"#,
    );
    report(&h, &old, 240_000);

    h.wait_for("the usage", |h| {
        area.read_with(&h.cx, |a, _| {
            a.usage()
                .statuses
                .get(&old)
                .is_some_and(|s| s.context_tokens == Some(240_000))
        })
    });
    assert_eq!(
        area.read_with(&h.cx, |a, _| a.fresh_offer(&old)),
        None,
        "not while working"
    );
    hook(&h, &old, r#"{"hook_event_name":"Stop"}"#);
    h.wait_for("the suggestion", |h| {
        area.read_with(&h.cx, |a, _| a.fresh_offer(&old).is_some())
    });
    let offer = area.read_with(&h.cx, |a, _| a.fresh_offer(&old).expect("offer"));
    assert_eq!((offer.reason, offer.tokens), (Reason::Size, 240_000));

    let (first, _) = active(&mut h, &area);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.continue_fresh(MAIN_WINDOW, &old, cx));
    });
    h.wait_for("the new Session", |h| {
        area.read_with(&h.cx, |a, _| {
            a.chips().len() == 2 && a.continued_label(&old).is_some()
        })
    });
    let new = area.read_with(&h.cx, |a, _| {
        let chips = a.chips();
        let new = chips.iter().find(|c| c.session != old).expect("a new chip");
        new.session.clone()
    });
    hook(
        &h,
        &new,
        r#"{"hook_event_name":"SessionStart","source":"startup"}"#,
    );
    let (second, terminal) = active(&mut h, &area);
    assert_ne!(first, second, "beside the old one");
    h.wait_for("the message in the prompt", |_| {
        screen_rows(&terminal)
            .iter()
            .any(|r| r.contains("This continues an earlier Session"))
    });
    assert!(area.read_with(&h.cx, |a, _| a.fresh_offer(&old).is_none()));
}
