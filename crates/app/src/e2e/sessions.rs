//! Claude or shell, and the darkened panes of a split, through the real app: real shells and a
//! stand-in program named `claude`.

use std::path::PathBuf;

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    ScrollDelta, ScrollEvent, point, px,
};
use kiln_core::Settings;
use kiln_core::layout::Axis;
use kiln_core::terminal::colors::Palette;
use kiln_core::terminal::{AgentPhase, TerminalHandle, TerminalId};
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use crate::session_bar::Launch;
use crate::terminal_area::TerminalArea;

pub(super) fn area(h: &mut Harness) -> Entity<TerminalArea> {
    h.view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area")
}

pub(super) fn active(h: &mut Harness, area: &Entity<TerminalArea>) -> (TerminalId, TerminalHandle) {
    area.read_with(&h.cx, |a, _| {
        let id = a.active_terminal(MAIN_WINDOW).expect("a tab");
        (id, a.terminal(id).expect("terminal"))
    })
}

/// A program the process list shows as `claude`, running until it reads `exit` and Enter. On
/// Windows a copy of `cmd.exe` with its message files; elsewhere a script.
pub(super) fn fake_claude(h: &Harness) -> PathBuf {
    let dir = h.neutral().join("bin");
    std::fs::create_dir_all(&dir).expect("bin dir");
    #[cfg(windows)]
    {
        let exe = dir.join("claude.exe");
        let cmd = std::env::var_os("ComSpec").expect("ComSpec");
        copy_unless_running(cmd.as_ref(), &exe);
        copy_messages(cmd.as_ref(), &dir);
        exe
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("claude");
        std::fs::write(&script, "#!/bin/sh\necho FAKE-CLAUDE\nwhile read -r line; do [ \"$line\" = exit ] && break; printf '\\a'; done\n").expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        script
    }
}

/// `cmd.exe` reads its texts from `<language>\cmd.exe.mui` beside itself. Without them under its
/// new name the copy prints "cannot find message text" and does not run properly.
#[cfg(windows)]
fn copy_messages(cmd: &std::path::Path, dir: &std::path::Path) {
    let system = cmd.parent().expect("the folder of cmd.exe");
    for entry in std::fs::read_dir(system).expect("system folder").flatten() {
        let messages = entry.path().join("cmd.exe.mui");
        if messages.is_file() {
            let language = dir.join(entry.file_name());
            std::fs::create_dir_all(&language).expect("language dir");
            copy_unless_running(&messages, &language.join("claude.exe.mui"));
        }
    }
}

/// The fixture folder is shared by every run on this machine, and a `claude.exe` of the run
/// before can outlive it for a moment: it cannot be removed or written over then, and it is the
/// same copy.
#[cfg(windows)]
fn copy_unless_running(from: &std::path::Path, to: &std::path::Path) {
    if let Err(e) = std::fs::copy(from, to) {
        let len = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).ok();
        assert!(
            len(to).is_some() && len(to) == len(from),
            "copy {}: {e}",
            from.display()
        );
    }
}

/// Waits until the agent typed into `t` runs. On a timeout the screen tells a slow machine
/// (the line typed, nothing yet) from a line the shell never got.
pub(super) fn wait_agent(h: &mut Harness, t: &TerminalHandle) {
    h.wait_for_or(
        "the agent's process",
        |_| t.agent_phase() == AgentPhase::Running,
        || {
            format!(
                ": phase {:?}, screen:\n{}",
                t.agent_phase(),
                screen_rows(t).join("\n")
            )
        },
    );
}

pub(super) fn screen_rows(t: &TerminalHandle) -> Vec<String> {
    t.snapshot(false, &Palette::default())
        .rows
        .iter()
        .map(|r| r.segs.iter().map(|s| s.text.as_str()).collect::<String>())
        .collect()
}

/// Waits until the [`fake_claude`] in `t` has greeted and gone quiet: a broken one still shows
/// in the process list, but its screen holds an error instead. ConPTY hands `cmd.exe`'s greeting
/// over in several reads, so the prompt after it is waited for: output still on its way would
/// change the terminal between two captures of a screenshot.
pub(super) fn wait_greeting(h: &mut Harness, t: &TerminalHandle) {
    h.wait_for("the fake claude's greeting", |_| {
        let rows = screen_rows(t);
        if cfg!(windows) {
            let prompt = rows.iter().rev().find(|r| !r.trim().is_empty());
            rows.iter().any(|r| r.starts_with("Microsoft Windows ["))
                && prompt.is_some_and(|r| r.trim_end().ends_with('>'))
        } else {
            rows.iter().any(|r| r.starts_with("FAKE-CLAUDE"))
        }
    });
}

/// Kiln looks for `kiln-hook` beside the running program, and a test binary may sit deeper in
/// Cargo's folders: put the built one (the stand-in never runs it) beside this one.
pub(super) fn hook_beside_this_test() {
    let exe = std::env::current_exe().expect("test binary");
    let name = format!("kiln-hook{}", std::env::consts::EXE_SUFFIX);
    let beside = exe.with_file_name(&name);
    if beside.is_file() {
        return;
    }
    let built = exe.ancestors().map(|d| d.join(&name)).find(|p| p.is_file());
    match built {
        Some(built) => std::fs::copy(built, &beside).map(drop),
        None => std::fs::write(&beside, b""),
    }
    .expect("place kiln-hook");
}

pub(super) fn wait_kind(
    h: &mut Harness,
    area: &Entity<TerminalArea>,
    id: TerminalId,
    kind: Launch,
) {
    let terminal = area.read_with(&h.cx, |a, _| a.terminal(id));
    h.wait_for_or(
        &format!("{kind:?}"),
        |h| area.read_with(&h.cx, |a, _| a.kind(id)) == kind,
        || {
            terminal.as_ref().map_or_else(String::new, |t| {
                format!(
                    ": agent {:?}, screen:\n{}",
                    t.agent_phase(),
                    screen_rows(t).join("\n")
                )
            })
        },
    );
}

#[test]
fn claude_typed_into_a_shell_marks_it_until_it_exits() {
    let mut h = Harness::new("kind-typed");
    h.open_workspace();
    let fake = fake_claude(&h);
    let area = area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let (id, t) = active(&mut h, &area);
    assert_eq!(area.read_with(&h.cx, |a, _| a.kind(id)), Launch::Shell);

    let path = fake.display();
    let line = if cfg!(windows) {
        format!("& '{path}'\r")
    } else {
        format!("'{path}'\r")
    };
    t.write(line.as_bytes());
    wait_kind(&mut h, &area, id, Launch::Claude);
    t.write(b"exit\r");
    wait_kind(&mut h, &area, id, Launch::Shell);
    assert!(t.is_alive(), "the shell is gone");
}

/// At `let ask = if cfg!(windows)`: The answer differs from the typed line in every shell.
#[test]
fn a_claude_session_that_exits_leaves_a_usable_shell() {
    hook_beside_this_test();
    let mut h = Harness::new("kind-session");
    h.open_workspace();
    let fake = fake_claude(&h);
    let area = area(&mut h);
    let settings = Settings {
        agent_command: format!("\"{}\"", fake.display()),
        playwright_mcp_command: String::new(),
        ..Settings::load_from(&h.dirs).expect("settings")
    };
    let ws = h.root.join("ws");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| {
            let ws = kiln_core::Workspace::open(&ws).expect("Workspace");
            a.set_context(ws, settings);
            a.start(MAIN_WINDOW, Launch::Claude, None, cx);
        });
    });
    h.wait_for("the Session's tab", |h| {
        if let Some(n) = area.read_with(&h.cx, |a, _| a.notice().map(str::to_owned)) {
            panic!("{n}");
        }
        area.read_with(&h.cx, |a, _| a.active_terminal(MAIN_WINDOW).is_some())
    });
    let (id, t) = active(&mut h, &area);
    assert_eq!(area.read_with(&h.cx, |a, _| a.kind(id)), Launch::Claude);
    wait_agent(&mut h, &t);

    t.write(b"exit\r");
    wait_kind(&mut h, &area, id, Launch::Shell);
    assert!(t.is_alive(), "the shell is gone");
    let ask = if cfg!(windows) {
        "echo \"still-$(40+2)\"\r"
    } else {
        "echo still-$((40+2))\r"
    };
    t.write(ask.as_bytes());
    h.wait_for("the shell to answer", |_| {
        t.with_model(|m| m.has_line_anywhere("still-42"))
    });
}

pub(super) fn send(h: &mut Harness, event: PlatformInput) {
    h.update(|window, cx| window.dispatch_event(event, cx));
    h.settle();
}

pub(super) fn click(h: &mut Harness, position: Point<Pixels>) {
    send(
        h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
    send(
        h,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseUpEvent::default()
        }),
    );
}

/// At `let print = if cfg!(windows)`: The shell then waits for input, so no late line lands under
/// the scrolled view.
#[test]
fn only_the_unfocused_pane_is_darkened_and_it_still_takes_the_mouse() {
    let mut h = Harness::new("dim");
    h.open_workspace();
    let area = area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let (_, left) = active(&mut h, &area);
    let focused = |h: &mut Harness| area.read_with(&h.cx, |a, _| a.layout().focus());
    let dimmed = |h: &mut Harness| {
        let mut panes: Vec<_> = area.read_with(&h.cx, |a, _| {
            a.dimmed_panes().borrow().iter().map(|k| k.1).collect()
        });
        panes.sort_by_key(|p| p.0);
        panes
    };
    let first = focused(&mut h);
    assert_eq!(dimmed(&mut h), [], "a single pane is never darkened");

    let print = if cfg!(windows) {
        "1..200 | % { \"row $_\" }; $null = Read-Host done\r"
    } else {
        "i=1; while [ $i -le 200 ]; do echo \"row $i\"; i=$((i+1)); done; printf done:; read x\r"
    };
    left.write(print.as_bytes());
    h.wait_for("200 lines", |_| {
        left.with_model(|m| m.has_line_anywhere("done:"))
    });
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the second pane", |h| focused(h) != first);
    let second = focused(&mut h);
    assert_eq!(dimmed(&mut h), [first]);

    let bounds = area.read_with(&h.cx, |a, _| {
        a.pane_bounds().borrow()[&(MAIN_WINDOW, first)]
    });
    let over_first = point(bounds.center().x, bounds.center().y);
    send(
        &mut h,
        PlatformInput::Scroll(ScrollEvent {
            position: over_first,
            delta: ScrollDelta::Lines(point(0.0, 3.0)),
            modifiers: Modifiers::default(),
            ..ScrollEvent::default()
        }),
    );
    assert_eq!(
        left.with_model(|m| m.display_offset()),
        3,
        "the wheel goes through the shade"
    );
    assert_eq!(focused(&mut h), second, "scrolling does not move the focus");

    click(&mut h, point(over_first.x, bounds.bottom() - px(20.0)));
    assert_eq!(focused(&mut h), first, "a click goes through the shade");
    assert_eq!(dimmed(&mut h), [second]);
}
