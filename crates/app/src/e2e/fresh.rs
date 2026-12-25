//! "Continue fresh" on a Claude Session with a large context.

use std::time::Duration;

use gpui::{
    Entity, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, SharedString, point, px,
};
use kiln_core::fresh::Reason;
use kiln_core::session::Binding;
use kiln_core::terminal::TerminalHandle;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use super::sessions::{active, area, screen_rows};
use super::status_bar::claude_with_usage;
use crate::cards_model::PanelTarget;
use crate::terminal_area::TerminalArea;
use crate::ticker::Ticker;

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

/// A large idle Session that is offered to be continued.
fn offered(name: &str) -> (Harness, Entity<Ticker>, Entity<TerminalArea>, String) {
    let binding = Binding::External {
        id: "EXT-1".to_owned(),
        url: "https://example.com/1".to_owned(),
    };
    let (mut h, ticker) = claude_with_usage(name, 1600.0, binding);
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
    (h, ticker, area, old)
}

/// The new Session's ID, once its chip is there. `old` is the one it takes over from.
fn new_session(h: &mut Harness, area: &Entity<TerminalArea>, old: &str) -> String {
    h.wait_for("the new Session", |h| {
        area.read_with(&h.cx, |a, _| a.chips().len() == 2)
    });
    area.read_with(&h.cx, |a, _| {
        let chips = a.chips();
        let new = chips.iter().find(|c| c.session != old).expect("a new chip");
        new.session.clone()
    })
}

fn started(h: &Harness, session: &str) {
    hook(
        h,
        session,
        r#"{"hook_event_name":"SessionStart","source":"startup"}"#,
    );
}

fn holds_message(terminal: &TerminalHandle) -> bool {
    screen_rows(terminal)
        .iter()
        .any(|r| r.contains("This continues an earlier Session"))
}

#[test]
fn a_large_idle_session_is_continued_beside_it_with_the_message_unsent() {
    let (mut h, _ticker, area, old) = offered("fresh");
    let (first, _) = active(&mut h, &area);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.continue_fresh(MAIN_WINDOW, &old, cx));
    });
    let new = new_session(&mut h, &area, &old);
    started(&h, &new);
    let (second, terminal) = active(&mut h, &area);
    assert_ne!(first, second, "beside the old one");
    h.wait_for("the message in the prompt", |_| holds_message(&terminal));
    assert!(area.read_with(&h.cx, |a, _| a.fresh_offer(&old).is_none()));
}

#[test]
fn nothing_is_pasted_after_what_the_user_typed_in_the_new_session() {
    let (mut h, _ticker, area, old) = offered("fresh-typed");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.continue_fresh(MAIN_WINDOW, &old, cx));
    });
    let new = new_session(&mut h, &area, &old);
    let (_, terminal) = active(&mut h, &area);
    terminal.write_user(b"x");
    started(&h, &new);
    h.wait_for("the notice", |h| {
        area.read_with(&h.cx, |a, _| {
            a.notice().is_some_and(|n| n.contains("was not pasted"))
        })
    });
    assert!(!holds_message(&terminal));
}

/// Lets the two-second poll run, more than once.
fn polls(h: &mut Harness) {
    for _ in 0..2 {
        h.cx.advance_clock(Duration::from_secs(2));
        h.settle();
    }
}

#[test]
fn a_session_is_continued_only_once_its_message_is_pasted() {
    let (mut h, _ticker, area, old) = offered("fresh-pasted");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.continue_fresh(MAIN_WINDOW, &old, cx));
    });
    let new = new_session(&mut h, &area, &old);
    polls(&mut h);
    assert_eq!(area.read_with(&h.cx, |a, _| a.chips().len()), 2);
    assert_eq!(area.read_with(&h.cx, |a, _| a.continued_label(&old)), None);
    let (_, terminal) = active(&mut h, &area);
    started(&h, &new);
    h.wait_for("the mark", |h| {
        area.read_with(&h.cx, |a, _| a.continued_label(&old).is_some())
    });
    h.wait_for("the message in the prompt", |_| holds_message(&terminal));
}

#[test]
fn a_typed_into_session_is_not_marked_continued() {
    let (mut h, _ticker, area, old) = offered("fresh-unmarked");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.continue_fresh(MAIN_WINDOW, &old, cx));
    });
    let new = new_session(&mut h, &area, &old);
    let (_, terminal) = active(&mut h, &area);
    terminal.write_user(b"x");
    started(&h, &new);
    h.wait_for("the notice", |h| {
        area.read_with(&h.cx, |a, _| {
            a.notice().is_some_and(|n| n.contains("was not pasted"))
        })
    });
    polls(&mut h);
    assert_eq!(area.read_with(&h.cx, |a, _| a.continued_label(&old)), None);
}

#[test]
fn a_cards_button_continues_in_the_window_of_its_panel() {
    let (mut h, _ticker, area, old) = offered("fresh-card");
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let shell = area
        .read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW))
        .expect("a shell");
    let other =
        h.cx.update(|cx| area.update(cx, |a, cx| a.detach(shell, cx)))
            .expect("detached");
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    let live = panel.read_with(&h.cx, |p, _| p.live().clone());
    h.cx.update(|cx| {
        panel.update(cx, |p, pcx| p.show(PanelTarget::Sessions, None, pcx));
    });
    h.settle();
    // The other window has the focus when the card is drawn.
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(other, cx)));
    let key = SharedString::from(old.clone());
    h.wait_for("the button", |h| {
        live.read_with(&h.cx, |l, _| l.painted.borrow().contains_key(&key))
    });
    h.settle();
    assert_eq!(
        area.read_with(&h.cx, |a, _| a.windows().focused()),
        other,
        "the other window"
    );
    let line = live.read_with(&h.cx, |l, _| l.painted.borrow()[&key]);
    let at = point(line.left() + px(20.0), line.center().y);
    h.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
    });
    let new = new_session(&mut h, &area, &old);
    let window = area.read_with(&h.cx, |a, _| {
        a.chips()
            .iter()
            .find(|c| c.session == new)
            .map(|c| c.window)
    });
    assert_eq!(window, Some(MAIN_WINDOW), "beside the old one");
}
