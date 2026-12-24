//! Kiln without a window (32.2): real shells and the stand-in `claude`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::Entity;
use kiln_core::terminal::{TerminalHandle, TerminalId};
use kiln_core::windows::MAIN_WINDOW;

use super::closing::{new_tab, start_claude, start_command};
use super::sessions::{area, screen_rows};
use super::{Harness, TIMEOUT};
use crate::app::AppView;
use crate::background::{self, QUIT_KEY};
use crate::notifier::{Desktop, Notice, Notifier};
use crate::terminal_area::TerminalArea;

#[derive(Default)]
struct Fake(Mutex<Vec<Notice>>);

impl Notifier for Fake {
    fn show(&self, notice: Notice, _: flume::Sender<Option<TerminalId>>) {
        self.0.lock().expect("notices").push(notice);
    }
}

impl Fake {
    fn titles(&self) -> Vec<String> {
        let shown = self.0.lock().expect("notices");
        shown.iter().map(|n| n.title.clone()).collect()
    }
}

fn notices(h: &mut Harness) -> Arc<Fake> {
    let fake = Arc::new(Fake::default());
    let desktop = Desktop(fake.clone());
    h.cx.update(|cx| cx.set_global(desktop));
    fake
}

/// The title bar's close, or the system's: true when the window went.
fn close(h: &mut Harness) -> bool {
    let view = h.view.clone();
    h.update(|window, cx| {
        let go = view.update(cx, |v, cx| v.close_main(window, cx));
        if go {
            window.remove_window();
        }
        go
    })
}

/// [`Harness::wait_for`] where there may be no window to draw.
fn wait(h: &mut Harness, what: &str, mut ok: impl FnMut(&mut Harness) -> bool) {
    let end = Instant::now() + TIMEOUT;
    loop {
        h.cx.run_until_parked();
        if ok(h) {
            return;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        h.cx.advance_clock(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn windows(h: &mut Harness) -> usize {
    h.cx.update(|cx| cx.windows().len())
}

fn has_quit(h: &mut Harness) -> bool {
    h.cx.update(|cx| background::has_quit(cx))
}

/// A second start, a notification's click or the Dock icon.
fn show(h: &mut Harness) {
    h.cx.update(|cx| background::show(cx).detach());
    wait(h, "a window", |h| h.cx.update(background::front).is_some());
    let (window, view) = h.cx.update(background::front).expect("a window");
    h.window = window;
    h.view = view;
    h.settle();
}

fn number(h: &Harness, area: &Entity<TerminalArea>, id: TerminalId) -> Option<u32> {
    area.read_with(&h.cx, |a, _| {
        a.numbers()
            .list()
            .into_iter()
            .find_map(|(n, t)| (t == id).then_some(n))
    })
}

fn shows(t: &TerminalHandle, text: &str) -> bool {
    screen_rows(t).iter().any(|r| r.contains(text))
}

/// At `h.cx.update(|cx|`: What reading the processes finds while the shell still runs its startup
/// files.
#[test]
fn a_shell_still_starting_does_not_keep_kiln_running() {
    let mut h = Harness::new("background-startup");
    h.open_workspace();
    let area = area(&mut h);
    let (id, _) = new_tab(&mut h, &area);
    h.cx.update(|cx| {
        area.update(cx, |a, _| {
            a.found_commands(vec![(id, Some("path_helper -s".to_owned()))]);
        });
    });

    assert!(close(&mut h));
    wait(&mut h, "Kiln to quit", has_quit);
}

/// At `assert!(close(&mut h));`: Closed again, Kiln quits once the Claude has ended.
#[test]
fn closing_keeps_a_working_claude_until_it_ends() {
    let mut h = Harness::new("background-claude");
    h.open_workspace();
    let area = area(&mut h);
    let fake = notices(&mut h);
    let (id, t) = start_claude(&mut h, &area, true);
    let was = number(&h, &area, id);
    h.cx.update(|cx| area.update(cx, |a, cx| a.detach(id, cx)));
    wait(&mut h, "the detached window", |h| windows(h) == 2);

    assert!(close(&mut h));
    wait(&mut h, "every window to close", |h| windows(h) == 0);
    assert_eq!(fake.titles(), ["1 Session keeps running"]);
    t.write(b"echo CAME-MEANWHILE\r");
    wait(&mut h, "output without a window", |_| {
        shows(&t, "CAME-MEANWHILE")
    });
    assert!(!has_quit(&mut h));

    show(&mut h);
    wait(&mut h, "the detached window again", |h| windows(h) == 2);
    assert_eq!(super::sessions::area(&mut h), area);
    assert_eq!(number(&h, &area, id), was);
    area.read_with(&h.cx, |a, _| {
        assert!(a.terminal(id).is_some_and(|t| t.is_alive()));
        assert_ne!(a.windows().window_of(id), Some(MAIN_WINDOW));
    });
    assert!(shows(&t, "CAME-MEANWHILE"));

    assert!(close(&mut h));
    wait(&mut h, "every window to close", |h| windows(h) == 0);
    assert!(!has_quit(&mut h));
    t.write(b"exit\r");
    wait(&mut h, "the quit", has_quit);
}

/// At `t.write(b"\r");`: Only a shell that was used is looked at.
///
/// At `assert!(!close(&mut h));`: The window waits while the shells are looked at.
#[test]
fn closing_with_nothing_running_quits_and_muted_says_nothing() {
    let mut h = Harness::new("background-empty");
    h.open_workspace();
    let area = area(&mut h);
    let fake = notices(&mut h);
    let (_, t) = new_tab(&mut h, &area);
    t.write(b"\r");
    assert!(!close(&mut h));
    wait(&mut h, "the quit", has_quit);
    assert!(fake.titles().is_empty());

    let mut h = Harness::new("background-muted");
    h.open_workspace();
    let area = super::sessions::area(&mut h);
    let fake = notices(&mut h);
    let view: Entity<AppView> = h.view.clone();
    h.cx.update(|cx| view.update(cx, |v, cx| v.toggle_mute(cx)));
    let (idle, _t) = start_claude(&mut h, &area, false);
    assert!(close(&mut h), "an idle Claude is a running agent");
    wait(&mut h, "the window to close", |h| windows(h) == 0);
    assert!(fake.titles().is_empty());
    area.read_with(&h.cx, |a, _| {
        assert!(a.terminal(idle).is_some_and(|t| t.is_alive()));
    });
}

#[test]
fn a_command_younger_than_the_poll_keeps_kiln() {
    let mut h = Harness::new("background-young");
    h.open_workspace();
    let area = area(&mut h);
    let (id, _t) = start_command(&mut h, &area);
    h.cx.update(|cx| area.update(cx, |a, _| a.forget_child(id)));
    assert!(!close(&mut h));
    wait(&mut h, "the window to close", |h| windows(h) == 0);
    assert!(!has_quit(&mut h));
}

/// macOS hides all the same: the Dock icon brings the window back.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_kiln_no_second_start_reaches_asks_instead_of_hiding() {
    let mut h = Harness::new("background-unreachable");
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| background::set_reachable(false, cx));
    let (_, _t) = start_command(&mut h, &area);
    assert!(!close(&mut h));
    h.wait_for("the question", |h| {
        area.read_with(&h.cx, |a, _| a.asking_to_quit())
    });
    assert_eq!(windows(&mut h), 1);
    assert!(!has_quit(&mut h));
}

#[test]
fn unsaved_edits_keep_the_window() {
    let mut h = Harness::new("background-unsaved");
    h.open_workspace();
    let (_, view) = super::files::open_text(&mut h, "notes.md", "one\n");
    h.update(|window, cx| view.update(cx, |v, cx| v.set_text("mine\n", window, cx)));
    h.settle();
    assert!(!close(&mut h));
    h.settle();
    assert_eq!(windows(&mut h), 1);
    assert!(!has_quit(&mut h));
}

#[test]
fn quit_asks_while_something_works() {
    let mut h = Harness::new("background-quit");
    h.open_workspace();
    let area = area(&mut h);
    let (_, _t) = start_command(&mut h, &area);
    h.press(QUIT_KEY);
    h.wait_for("the question", |h| {
        area.read_with(&h.cx, |a, _| a.asking_to_quit())
    });
    assert!(!has_quit(&mut h));

    let mut h = Harness::new("background-quit-idle");
    h.open_workspace();
    let area = super::sessions::area(&mut h);
    h.press(QUIT_KEY);
    wait(&mut h, "the quit", |h| {
        has_quit(h) || area.read_with(&h.cx, |a, _| a.quit_confirmed)
    });
}
