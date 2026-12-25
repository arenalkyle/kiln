//! Closing what still works (31.2): real shells and the stand-in `claude`.

use std::cell::RefCell;

use gpui::Entity;
use kiln_core::terminal::{Signal, TerminalHandle, TerminalId};
use kiln_core::windows::MAIN_WINDOW;
use kiln_core::work::Work;

use super::Harness;
use super::sessions::{active, area, fake_claude, screen_rows, wait_greeting};
use crate::terminal_area::TerminalArea;

const CLOSE_TAB: &str = if cfg!(target_os = "macos") {
    "cmd-w"
} else {
    "ctrl-shift-w"
};

pub(super) fn new_tab(
    h: &mut Harness,
    area: &Entity<TerminalArea>,
) -> (TerminalId, TerminalHandle) {
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    active(h, area)
}

fn work(h: &Harness, area: &Entity<TerminalArea>, id: TerminalId) -> Work {
    area.read_with(&h.cx, |a, _| a.work(id, true))
}

fn wait_work(h: &mut Harness, area: &Entity<TerminalArea>, id: TerminalId, wanted: Work) {
    let seen = RefCell::new(String::new());
    h.wait_for_or(
        &format!("{wanted:?}"),
        |h| {
            let now = work(h, area, id);
            if now != wanted {
                *seen.borrow_mut() = state(h, area, id, now);
            }
            now == wanted
        },
        || seen.borrow().clone(),
    );
}

/// What [`work`] is made of, and the screen, for a wait that timed out.
fn state(h: &Harness, area: &Entity<TerminalArea>, id: TerminalId, now: Work) -> String {
    area.read_with(&h.cx, |a, _| {
        let terminal = a.terminal(id);
        let header = a.header(id);
        format!(
            "\nwork {now:?}, kind {:?}, last signal {:?}, reports status {:?}, \
             header (claude, child, command) {:?}\n{}",
            a.kind(id),
            a.idle.last_signal(id),
            terminal.as_ref().map(|t| t.reports_status()),
            header.map(|h| (h.claude, h.child, &h.command)),
            terminal.map_or_else(String::new, |t| screen_rows(&t)
                .join("\n")
                .trim_end()
                .into()),
        )
    })
}

/// The question above terminal `id`'s pane.
fn question(h: &Harness, area: &Entity<TerminalArea>, id: TerminalId) -> Option<String> {
    area.read_with(&h.cx, |a, _| {
        let pane = a.windows().layout(MAIN_WINDOW)?.pane_of(id)?;
        a.close_prompt_text(MAIN_WINDOW, Some(pane))
    })
}

fn alive(h: &Harness, area: &Entity<TerminalArea>, id: TerminalId) -> bool {
    area.read_with(&h.cx, |a, _| a.terminal(id).is_some_and(|t| t.is_alive()))
}

/// The stand-in `claude` in a new tab. `working` has the shell report first that it works.
pub(super) fn start_claude(
    h: &mut Harness,
    area: &Entity<TerminalArea>,
    working: bool,
) -> (TerminalId, TerminalHandle) {
    let fake = fake_claude(h);
    let (id, t) = new_tab(h, area);
    let path = fake.display();
    let line = if cfg!(windows) {
        let report = "[Console]::Write(\"$([char]27)]7501;state=working$([char]7)\"); ";
        format!("{}& '{path}'\r", if working { report } else { "" })
    } else {
        let report = "printf '\\033]7501;state=working\\007'; ";
        format!("{}'{path}'\r", if working { report } else { "" })
    };
    t.write(line.as_bytes());
    wait_greeting(h, &t);
    let wanted = if working {
        Work::Working
    } else {
        Work::AgentOpen
    };
    wait_work(h, area, id, wanted);
    if working {
        area.read_with(&h.cx, |a, _| {
            assert_eq!(a.idle.last_signal(id), Some(Signal::Busy));
        });
    }
    (id, t)
}

pub(super) fn start_command(
    h: &mut Harness,
    area: &Entity<TerminalArea>,
) -> (TerminalId, TerminalHandle) {
    let (id, t) = new_tab(h, area);
    t.write(if cfg!(windows) {
        b"ping -n 20 127.0.0.1\r"
    } else {
        b"sleep 20\r"
    });
    wait_work(h, area, id, Work::Command);
    (id, t)
}

/// At `h.cx.update(|cx|`: What reading the processes finds while the shell still runs its startup
/// files.
#[test]
fn a_shell_nothing_was_entered_in_closes_at_once() {
    let mut h = Harness::new("closing-startup");
    h.open_workspace();
    let area = area(&mut h);
    let (id, _) = new_tab(&mut h, &area);
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.found_commands(vec![(id, Some("path_helper -s".to_owned()))]);
            a.close_tab(id, cx);
        });
    });
    h.settle();
    assert_eq!(question(&h, &area, id), None);
    h.wait_for("the shell to close", |h| !alive(h, &area, id));
}

/// At `close(&mut h, shell);`: Neither an empty shell nor an idle Claude asks.
#[test]
fn a_working_claude_is_asked_about_and_idle_things_are_not() {
    let mut h = Harness::new("closing-claude");
    h.open_workspace();
    let area = area(&mut h);
    let (shell, _) = new_tab(&mut h, &area);
    let (idle, _t) = start_claude(&mut h, &area, false);
    let (id, _t2) = start_claude(&mut h, &area, true);
    let close = |h: &mut Harness, id| {
        h.cx.update(|cx| area.update(cx, |a, cx| a.close_tab(id, cx)));
        h.settle();
    };

    close(&mut h, shell);
    close(&mut h, idle);
    h.wait_for("both to close", |h| {
        !alive(h, &area, shell) && !alive(h, &area, idle)
    });
    assert!(area.read_with(&h.cx, |a, _| a.closing.is_none()));

    close(&mut h, id);
    let number = area.read_with(&h.cx, |a, _| a.numbers().get(id).expect("number"));
    assert_eq!(
        question(&h, &area, id),
        Some(format!("Session {number} is still working. Close it?"))
    );
    h.press("escape");
    assert_eq!(question(&h, &area, id), None);
    assert!(alive(&h, &area, id));

    h.press(CLOSE_TAB);
    assert!(
        question(&h, &area, id).is_some(),
        "the shortcut did not ask"
    );
    h.press(CLOSE_TAB);
    assert!(alive(&h, &area, id));
    h.press("enter");
    assert_eq!(question(&h, &area, id), None);
    assert!(alive(&h, &area, id));

    h.press(CLOSE_TAB);
    h.press("tab");
    h.press("enter");
    assert!(!alive(&h, &area, id));
    assert_eq!(question(&h, &area, id), None);
}

/// At `h.wait_for("one left", |h|`: The command ends by itself.
#[test]
fn a_pane_names_all_and_the_question_goes_when_the_work_ends() {
    let mut h = Harness::new("closing-pane");
    h.open_workspace();
    let area = area(&mut h);
    let (claude, t) = start_claude(&mut h, &area, true);
    let (command, _t2) = start_command(&mut h, &area);
    h.wait_for("the command line", |h| {
        area.read_with(&h.cx, |a, _| {
            a.header(command).is_some_and(|h| h.command.is_some())
        })
    });

    h.cx.update(|cx| area.update(cx, |a, cx| a.close_pane(MAIN_WINDOW, cx)));
    h.settle();
    let asked = question(&h, &area, claude).expect("a question");
    assert!(
        asked.contains("is still working and `") && asked.ends_with("Close them?"),
        "{asked}"
    );

    h.wait_for("one left", |h| {
        question(h, &area, claude).is_some_and(|q| q.ends_with("Close it?"))
    });
    t.write(b"exit\r");
    h.wait_for("the question to go", |h| {
        area.read_with(&h.cx, |a, _| a.closing.is_none())
    });
    assert!(alive(&h, &area, claude) && alive(&h, &area, command));
}

#[test]
fn quitting_with_work_running_asks() {
    let mut h = Harness::new("closing-quit");
    h.open_workspace();
    let area = area(&mut h);
    let (claude, _t) = start_claude(&mut h, &area, true);
    let (command, _t2) = start_command(&mut h, &area);
    let view = h.view.clone();
    let quit = |h: &mut Harness| {
        let quit =
            h.cx.update(|cx| view.update(cx, |v, cx| v.confirm_quit(cx)));
        h.settle();
        quit
    };
    let asked = |h: &Harness| area.read_with(&h.cx, |a, _| a.close_prompt_text(MAIN_WINDOW, None));

    assert!(!quit(&mut h));
    assert_eq!(
        asked(&h).as_deref(),
        Some("1 Session is still working and 1 command still runs. Quit Kiln and end them?")
    );
    h.press("escape");
    assert_eq!(asked(&h), None);
    assert!(alive(&h, &area, claude) && alive(&h, &area, command));

    assert!(!quit(&mut h));
    h.cx.update(|cx| area.update(cx, |a, cx| a.close_anyway(cx)));
    assert!(area.read_with(&h.cx, |a, _| a.quit_confirmed));
}

/// Starts a command and forgets that the header poll saw it, as just after Enter.
fn close_before_the_poll(
    h: &mut Harness,
    area: &Entity<TerminalArea>,
    id: TerminalId,
    close: impl FnOnce(&mut TerminalArea, &mut gpui::Context<TerminalArea>),
) {
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            a.forget_child(id);
            assert_eq!(a.work(id, true), Work::Nothing);
            close(a, cx);
        });
    });
}

#[test]
fn a_command_younger_than_the_poll_is_still_asked_about() {
    let mut h = Harness::new("closing-young");
    h.open_workspace();
    let area = area(&mut h);
    let (id, _t) = start_command(&mut h, &area);
    close_before_the_poll(&mut h, &area, id, |a, cx| {
        a.close_tab(id, cx);
        a.close_tab(id, cx);
        assert_eq!(a.checking.len(), 1);
    });
    h.wait_for("the question", |h| question(h, &area, id).is_some());
    assert!(alive(&h, &area, id));
    h.press("escape");

    close_before_the_poll(&mut h, &area, id, |a, cx| assert!(!a.confirm_quit(cx)));
    h.wait_for("the question to quit", |h| {
        area.read_with(&h.cx, |a, _| a.asking_to_quit())
    });
    assert!(!area.read_with(&h.cx, |a, _| a.quit_confirmed));
}

/// At `t.write(b"\r");`: Only a shell that was used is looked at.
#[test]
fn quitting_with_empty_shells_quits_after_looking() {
    let mut h = Harness::new("closing-empty");
    h.open_workspace();
    let area = area(&mut h);
    let (_, t) = new_tab(&mut h, &area);
    t.write(b"\r");
    let quit =
        h.cx.update(|cx| area.update(cx, |a, cx| a.confirm_quit(cx)));
    assert!(!quit);
    h.wait_for("the quit", |h| {
        area.read_with(&h.cx, |a, _| a.quit_confirmed)
    });
}

/// At `let elsewhere = h.update(|window, cx|`: The user goes on to type somewhere else.
#[test]
fn work_ending_leaves_the_keyboard_where_it_is() {
    let mut h = Harness::new("closing-focus");
    h.open_workspace();
    let area = area(&mut h);
    let (id, t) = start_claude(&mut h, &area, true);
    h.cx.update(|cx| area.update(cx, |a, cx| a.close_tab(id, cx)));
    h.settle();
    assert!(question(&h, &area, id).is_some());

    let elsewhere = h.update(|window, cx| {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        focus
    });
    h.settle();
    t.write(b"exit\r");
    h.wait_for("the question to go", |h| {
        area.read_with(&h.cx, |a, _| a.closing.is_none())
    });
    assert!(h.update(|window, _| elsewhere.is_focused(window)));
}
