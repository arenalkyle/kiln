//! Terminal scrolling through the real app: wheel and mouse events dispatched at the window, a
//! real shell (or a stand-in full-screen program) behind the terminal.

use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, point, px,
};
use kiln_core::layout::{Axis, TabSpec};
use kiln_core::terminal::TerminalHandle;
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;
use crate::terminal_view::TerminalView;

/// Opens a tab and returns its view and terminal once it has been laid out.
fn open(h: &mut Harness, spec: Option<TabSpec>) -> (Entity<TerminalView>, TerminalHandle) {
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    h.cx.update(|cx| {
        area.update(cx, |a, cx| match spec {
            Some(spec) => {
                a.open_tab(MAIN_WINDOW, spec, cx);
            }
            None => a.new_tab(MAIN_WINDOW, cx),
        })
    });
    h.settle();
    area.read_with(&h.cx, |a, _| {
        let id = a.active_terminal(MAIN_WINDOW).expect("a tab");
        (
            a.terminal_view(id).expect("view"),
            a.terminal(id).expect("terminal"),
        )
    })
}

fn send(h: &mut Harness, event: PlatformInput) {
    h.update(|window, cx| window.dispatch_event(event, cx));
    h.settle();
}

/// Three lines of a mouse wheel notch, as Windows reports it (Shift moves it to the x axis).
fn wheel(h: &mut Harness, position: Point<Pixels>, lines: f32, shift: bool) {
    let delta = if shift {
        point(lines, 0.0)
    } else {
        point(0.0, lines)
    };
    send(
        h,
        PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Lines(delta),
            modifiers: Modifiers {
                shift,
                ..Modifiers::default()
            },
            ..ScrollEvent::default()
        }),
    );
}

pub(super) fn down(h: &mut Harness, position: Point<Pixels>) {
    send(
        h,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..MouseDownEvent::default()
        }),
    );
}

fn drag_to(h: &mut Harness, position: Point<Pixels>) {
    send(
        h,
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            ..MouseMoveEvent::default()
        }),
    );
}

pub(super) fn up(h: &mut Harness, position: Point<Pixels>) {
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

#[test]
fn shell_scrollback_by_wheel_and_scrollbar() {
    let mut h = Harness::new("scroll-shell");
    h.open_workspace();
    let cwd = h.neutral().to_path_buf();
    let area = super::sessions::area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    let (view, t) = open(&mut h, None);
    assert!(
        view.read_with(&h.cx, |v, _| v.thumb().is_none()),
        "no history yet"
    );
    // The shell then waits for input: a newline or prompt still on its way after the last row
    // would add a line of history under the scrolled view.
    let print = if cfg!(windows) {
        "1..200 | % { \"row $_\" }; $null = Read-Host done\r"
    } else {
        "i=1; while [ $i -le 200 ]; do echo \"row $i\"; i=$((i+1)); done; printf done:; read x\r"
    };
    // Typed before the prompt, the line would be echoed twice.
    if cfg!(unix) {
        h.wait_for("the prompt", |_| t.with_model(|m| m.has_line_anywhere("$")));
    }
    t.write(print.as_bytes());
    h.wait_for("200 lines", |_| {
        t.with_model(|m| m.has_line_anywhere("done:"))
    });
    assert!(t.with_model(|m| m.has_line_anywhere("row 200")));
    let history = t.with_model(|m| m.history_size());
    let offset = || t.with_model(|m| m.display_offset());
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let over_text = point(gutter.left() - px(100.0), gutter.center().y);

    wheel(&mut h, over_text, 3.0, false);
    assert_eq!(offset(), 3, "wheel up");
    wheel(&mut h, over_text, -3.0, false);
    assert_eq!(offset(), 0, "wheel down");

    // Drag the thumb from the bottom to past the top, leaving the terminal on the way.
    let thumb = view.read_with(&h.cx, |v, _| v.thumb().expect("a scrollbar"));
    let grab = point(
        gutter.center().x,
        gutter.top() + px(thumb.top + thumb.height / 2.0),
    );
    down(&mut h, grab);
    drag_to(&mut h, point(px(2.0), px(0.0)));
    assert_eq!(offset(), history, "dragged to the oldest line");
    assert!(t.with_model(|m| m.screen_has_line("row 1")));
    up(&mut h, point(px(2.0), px(0.0)));
    drag_to(&mut h, grab);
    assert_eq!(offset(), history, "a released thumb does not follow");

    // A click on the track below the thumb pages towards the bottom.
    let rows = t.with_model(|m| m.size().lines);
    let below = point(gutter.center().x, gutter.bottom() - px(2.0));
    down(&mut h, below);
    up(&mut h, below);
    assert_eq!(offset(), history - rows);
    wheel(&mut h, over_text, 40.0, false);
    h.screenshot_pending("scrollbar");
    h.finish();
}

/// The full path for a full-screen program: its modes come through the pty, the wheel over its
/// view reaches it as mouse reports, and there is no Kiln scrollbar (it keeps its own history).
#[cfg(windows)]
#[cfg_attr(not(target_arch = "x86_64"), ignore = "no vendored ConPTY")]
#[test]
fn full_screen_program_gets_wheel_reports() {
    let mut h = Harness::new("scroll-tui");
    h.open_workspace();
    let dir = std::path::absolute(&h.root).expect("scratch path");
    let (script, log) = (dir.join("tui.ps1"), dir.join("input.log"));
    std::fs::write(&script, TUI).expect("script");
    let args = ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"];
    let spec = TabSpec {
        title: "tui".into(),
        program: Some("powershell.exe".into()),
        args: args
            .iter()
            .map(|a| (*a).to_string())
            .chain([script.display().to_string(), log.display().to_string()])
            .collect(),
        ..TabSpec::default()
    };
    let (view, t) = open(&mut h, Some(spec));
    h.wait_for("the program's modes", |_| {
        t.with_model(|m| {
            m.mode().contains(
                kiln_core::terminal::TermMode::ALT_SCREEN
                    | kiln_core::terminal::TermMode::SGR_MOUSE,
            ) && m.has_line_anywhere("TUI-READY")
        })
    });
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    wheel(
        &mut h,
        point(gutter.left() - px(100.0), gutter.center().y),
        3.0,
        false,
    );
    h.wait_for("the wheel reports", |_| {
        std::fs::read_to_string(&log).is_ok_and(|s| s.matches("\x1b[<64;").count() == 3)
    });
    assert!(view.read_with(&h.cx, |v, _| v.thumb().is_none()));
}

/// A program with mouse reporting on the primary screen: Shift+wheel is Kiln's scrollback.
#[cfg(windows)]
#[test]
fn shift_wheel_scrolls_kiln_while_the_program_reads_the_mouse() {
    let mut h = Harness::new("scroll-shift");
    h.open_workspace();
    let (view, t) = open(&mut h, None);
    // The shell then waits for input, so no late line lands under the scrolled view.
    t.write(b"1..200 | % { \"row $_\" }; $null = Read-Host done\r");
    h.wait_for("200 lines", |_| {
        t.with_model(|m| m.has_line_anywhere("done:"))
    });
    t.with_model(|m| m.feed(b"\x1b[?1000h\x1b[?1006h"));
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let over_text = point(gutter.left() - px(100.0), gutter.center().y);
    wheel(&mut h, over_text, 3.0, true);
    assert_eq!(t.with_model(|m| m.display_offset()), 3);
}

#[cfg(windows)]
const TUI: &str = r#"param($log)
Add-Type -Namespace K -Name C -MemberDefinition '[DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int n); [DllImport("kernel32.dll")] public static extern bool SetConsoleMode(IntPtr h, uint m); [DllImport("kernel32.dll")] public static extern bool ReadFile(IntPtr h, byte[] b, int n, out int r, IntPtr o);'
$in = [K.C]::GetStdHandle(-10)
[void][K.C]::SetConsoleMode($in, 0x200)
$e = [char]27
[Console]::Write("$e[?1049h$e[?1000h$e[?1006hTUI-READY")
$b = New-Object byte[] 256
$n = 0
while ([K.C]::ReadFile($in, $b, 256, [ref]$n, [IntPtr]::Zero)) {
    [IO.File]::AppendAllText($log, [Text.Encoding]::ASCII.GetString($b, 0, $n))
}
"#;

/// Stands in for Claude Code: 100 lines of shell output, then on Enter a run of its own
/// marked like Claude's, with 60 lines on the next Enter, ended by the one after.
fn fake_claude(dir: &std::path::Path) -> TabSpec {
    let (program, args, name, script): (_, &[&str], _, _) = if cfg!(windows) {
        (
            "powershell.exe",
            &["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"],
            "claude.ps1",
            r#"$e = [char]27
1..100 | ForEach-Object { [Console]::WriteLine("shell $_") }
[void][Console]::ReadLine()
[Console]::Write("$e[?2004h$e[?2031h$e]7501;state=idle$e\")
[Console]::WriteLine("ready")
[void][Console]::ReadLine()
1..60 | ForEach-Object { [Console]::WriteLine("run $_") }
[void][Console]::ReadLine()
[Console]::Write("$e[?2031l$e[?2004l")
[Console]::WriteLine("after")
[void][Console]::ReadLine()
"#,
        )
    } else {
        (
            "/bin/sh",
            &[],
            "claude.sh",
            r#"i=1; while [ $i -le 100 ]; do echo "shell $i"; i=$((i+1)); done
read x
printf '\033[?2004h\033[?2031h\033]7501;state=idle\033\\'
echo ready
read x
i=1; while [ $i -le 60 ]; do echo "run $i"; i=$((i+1)); done
read x
printf '\033[?2031l\033[?2004l'
echo after
read x
"#,
        )
    };
    let path = std::path::absolute(dir).expect("scratch path").join(name);
    std::fs::write(&path, script).expect("script");
    TabSpec {
        title: "claude".into(),
        program: Some(program.into()),
        args: args
            .iter()
            .map(|a| (*a).to_string())
            .chain([path.display().to_string()])
            .collect(),
        ..TabSpec::default()
    }
}

/// A run swaps the terminal's screen: the scrollbar measures what is in front, and nothing
/// held on the old screen (scroll position, thumb drag, selection) carries over.
#[cfg_attr(
    all(windows, not(target_arch = "x86_64")),
    ignore = "no vendored ConPTY"
)]
#[test]
fn a_claude_run_swaps_the_scrollback() {
    let mut h = Harness::new("scroll-claude-run");
    h.open_workspace();
    let spec = fake_claude(&h.root);
    let (view, t) = open(&mut h, Some(spec));
    h.wait_for("the shell's lines", |_| {
        t.with_model(|m| m.has_line_anywhere("shell 100"))
    });
    let history = || t.with_model(|m| m.history_size());
    let offset = || t.with_model(|m| m.display_offset());
    let thumb = |h: &Harness| view.read_with(&h.cx, |v, _| v.thumb().map(|t| t.height));
    let shell_history = history();
    let shell_thumb = thumb(&h).expect("a scrollbar");
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let over_text = point(gutter.left() - px(100.0), gutter.center().y);

    // A selection dragged in the shell, still held when the run starts.
    down(&mut h, over_text);
    drag_to(&mut h, over_text - point(px(100.0), px(40.0)));
    assert!(view.read_with(&h.cx, |v, _| v.selection_text().is_some()));
    t.write(b"\r");
    h.wait_for("the run's screen", |_| {
        t.with_model(|m| m.has_line_anywhere("ready"))
    });
    let selected = view.read_with(&h.cx, |v, _| v.selection_text());
    drag_to(&mut h, point(px(2.0), px(0.0)));
    assert!(t.with_model(|m| m.held()), "held, without a highlight");
    assert_eq!(view.read_with(&h.cx, |v, _| v.selection_text()), selected);
    assert!(thumb(&h).is_none(), "nothing to scroll at the start");
    up(&mut h, point(px(2.0), px(0.0)));

    t.write(b"\r");
    h.wait_for("the run's lines", |_| {
        t.with_model(|m| m.has_line_anywhere("run 60"))
    });
    assert!(!t.with_model(|m| m.has_line_anywhere("shell 100")));
    assert!(history() < shell_history, "only the run");

    // A split resizes the terminal while the run is in front.
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    let cols = t.with_model(|m| m.size().cols);
    h.cx.update(|cx| area.update(cx, |a, cx| a.split(MAIN_WINDOW, Axis::Row, cx)));
    h.wait_for("the narrower terminal", |_| {
        t.with_model(|m| m.size().cols < cols)
    });
    assert!(t.with_model(|m| m.has_line_anywhere("run 60")));

    // Scrolled up with the thumb held when the run ends.
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let thumb_at = view.read_with(&h.cx, |v, _| v.thumb().expect("a scrollbar"));
    let grab = point(
        gutter.center().x,
        gutter.top() + px(thumb_at.top + thumb_at.height / 2.0),
    );
    down(&mut h, grab);
    drag_to(&mut h, point(grab.x, gutter.top()));
    assert!(offset() > 0);
    t.write(b"\r");
    h.wait_for("the shell's screen", |_| {
        t.with_model(|m| m.has_line_anywhere("after"))
    });
    assert_eq!(offset(), 0, "the live screen");
    drag_to(&mut h, point(grab.x, gutter.top()));
    assert_eq!(offset(), 0, "the drag is over");
    assert!(t.with_model(|m| m.has_line_anywhere("shell 1")));
    assert!(!t.with_model(|m| m.has_line_anywhere("run 60")));
    assert!(history() >= shell_history / 2);
    assert!(thumb(&h).is_some_and(|now| now < shell_thumb * 2.0));
    up(&mut h, grab);
    h.finish();
}
