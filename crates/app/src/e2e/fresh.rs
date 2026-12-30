//! "Continue fresh" on a Claude Session with a large context.

use std::time::Duration;

use gpui::{
    Entity, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, SharedString, point, px,
};
use kiln_core::accounts::First;
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::fresh::Reason;
use kiln_core::session::{Binding, SessionId, account_of};
use kiln_core::settings::Account;
use kiln_core::terminal::TerminalHandle;
use kiln_core::terminal::colors::Palette;
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::MAIN_WINDOW;

use super::sessions::{active, area, screen_rows};
use super::status_bar::{claude_with_usage, claude_with_usage_within};
use super::{Harness, LOADED_TIMEOUT, TIMEOUT};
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
    report_model(h, session, "claude-opus-5-6", tokens);
}

fn report_model(h: &Harness, session: &str, model: &str, tokens: u64) {
    let payload = format!(
        r#"{{"model":{{"id":"{model}"}},"context_window":{{"used_percentage":90,"current_usage":{{"input_tokens":{tokens}}}}}}}"#
    );
    let line = format!(
        r#"{{"v":1,"ts":"{}","session":"{session}","payload":{payload}}}"#,
        now()
    );
    let path = h.dirs.statusline_dir().join(format!("{session}.json"));
    std::fs::write(path, line).expect("a snapshot");
}

fn offered(name: &str) -> (Harness, Entity<Ticker>, Entity<TerminalArea>, String) {
    offered_within(name, TIMEOUT)
}

/// A large idle Session that is offered to be continued, each wait taking up to `limit`.
fn offered_within(
    name: &str,
    limit: Duration,
) -> (Harness, Entity<Ticker>, Entity<TerminalArea>, String) {
    let binding = Binding::External {
        id: "EXT-1".to_owned(),
        url: "https://example.com/1".to_owned(),
    };
    let (mut h, ticker) = claude_with_usage_within(name, 1600.0, binding, limit);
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

fn spaced_screen(terminal: &TerminalHandle) -> String {
    let mut screen = String::new();
    let cols = terminal.with_model(|m| m.size().cols);
    for row in terminal.snapshot(false, &Palette::default()).rows {
        let mut col = 0;
        for seg in row.segs {
            screen.extend(std::iter::repeat_n(' ', seg.col.saturating_sub(col)));
            screen.push_str(&seg.text);
            col = seg.col + seg.cells;
        }
        screen.extend(std::iter::repeat_n(' ', cols.saturating_sub(col)));
    }
    screen
}

#[cfg(unix)]
fn record_input(h: &Harness) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = h.neutral().join("bin");
    let received = bin.join("received");
    let script = format!(
        "#!/bin/sh\nstty raw -echo opost ocrnl\nprintf '\\033[?2004hRECORDING\\r\\n'\ntee '{}'\n",
        received.display()
    );
    let next = bin.join("claude.next");
    std::fs::write(&next, script).expect("script");
    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    std::fs::rename(&next, bin.join("claude")).expect("the fake claude");
    received
}

#[test]
fn a_large_idle_session_is_continued_beside_it_with_the_message_unsent() {
    let (mut h, _ticker, area, old) = offered("fresh");
    #[cfg(unix)]
    let received = record_input(&h);
    let first_account = h.root.join("first");
    std::fs::create_dir_all(&first_account).expect("the first account");
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            let mut settings = a.settings().expect("settings");
            settings.accounts = vec![Account {
                id: "work".into(),
                name: "Work".into(),
                colour: "teal".into(),
                ..Account::default()
            }];
            a.set_context(ws, settings);
            a.set_first_account(First {
                json: first_account.join(".claude.json"),
                dir: first_account,
            });
        });
    });
    let account = KilnEvent::SessionAccount {
        account: "work".to_owned(),
    };
    append_line(
        &h.dirs.events_dir().join(format!("{old}.jsonl")),
        &kiln_line(&old, OffsetDateTime::now_utc(), &account),
    )
    .expect("the account line");
    let (first, _) = active(&mut h, &area);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.continue_fresh(MAIN_WINDOW, &old, cx));
    });
    let new = new_session(&mut h, &area, &old);
    let (second, terminal) = active(&mut h, &area);
    assert_ne!(first, second, "beside the old one");
    h.wait_for("the model on the command line", |_| {
        spaced_screen(&terminal)
            .replace(['"', '\''], "")
            .contains("--model claude-opus-5-6")
    });
    let id = SessionId::parse(&new).expect("a Session ID");
    assert_eq!(account_of(&h.dirs, &id).as_deref(), Some("work"));
    #[cfg(unix)]
    h.wait_for("the program reading the prompt", |_| {
        screen_rows(&terminal)
            .iter()
            .any(|r| r.contains("RECORDING"))
    });
    started(&h, &new);
    h.wait_for("the message in the prompt", |_| holds_message(&terminal));
    #[cfg(unix)]
    {
        terminal.write(b"END");
        let mut input = Vec::new();
        h.wait_for("all of the input", |_| {
            input = std::fs::read(&received).unwrap_or_default();
            input.ends_with(b"END")
        });
        assert!(
            input.ends_with(b"\x1b[201~END"),
            "sent after the message: {:?}",
            String::from_utf8_lossy(&input)
        );
    }
    assert!(area.read_with(&h.cx, |a, _| a.fresh_offer(&old).is_none()));
    let prompts = area.read_with(&h.cx, |a, _| {
        a.sessions().iter().find(|s| s.id == new).map(|s| s.prompts)
    });
    assert_eq!(prompts, Some(0));
}

#[test]
fn a_long_context_key_offers_to_continue() {
    let binding = Binding::External {
        id: "EXT-1".to_owned(),
        url: "https://example.com/1".to_owned(),
    };
    let (mut h, _ticker) = claude_with_usage("fresh-long-context", 1600.0, binding);
    let area = area(&mut h);
    let old = area.read_with(&h.cx, |a, _| a.chips()[0].session.clone());
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            let mut settings = a.settings().expect("settings");
            settings
                .fresh_suggest_models
                .insert("claude-opus-5-6[1m]".into(), 150_000);
            a.set_context(ws, settings);
        });
    });
    hook(
        &h,
        &old,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"Fix the parser"}"#,
    );
    report_model(&h, &old, "claude-opus-5-6[1m]", 160_000);
    hook(&h, &old, r#"{"hook_event_name":"Stop"}"#);
    h.wait_for("the suggestion", |h| {
        area.read_with(&h.cx, |a, _| a.fresh_offer(&old).is_some())
    });
    let offer = area.read_with(&h.cx, |a, _| a.fresh_offer(&old).expect("offer"));
    assert_eq!((offer.reason, offer.tokens), (Reason::Size, 160_000));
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
    let (mut h, _ticker, area, old) = offered_within("fresh-card", LOADED_TIMEOUT);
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

/// With no account left the new Session waits for one, and so does its message.
#[test]
fn a_continuation_held_for_an_account_keeps_its_message() {
    let (mut h, _ticker, area, old) = offered("fresh-held");
    let ws = kiln_core::Workspace::open(h.root.join("ws")).expect("Workspace");
    let removed = |h: &mut Harness, removed: bool| {
        h.cx.update(|cx| {
            area.update(cx, |a, _| {
                let mut settings = a.settings().expect("settings");
                settings.first_account_removed = removed;
                a.set_context(ws.clone(), settings);
            });
        });
    };
    removed(&mut h, true);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| a.continue_fresh(MAIN_WINDOW, &old, cx));
    });
    polls(&mut h);
    assert_eq!(area.read_with(&h.cx, |a, _| a.chips().len()), 1, "held");

    removed(&mut h, false);
    h.cx.update(|cx| area.update(cx, |a, cx| assert!(a.account_step_ended(cx))));
    let new = new_session(&mut h, &area, &old);
    let (_, terminal) = active(&mut h, &area);
    started(&h, &new);
    h.wait_for("the message in the prompt", |_| holds_message(&terminal));
}
