//! Terminal scrolling through the real app: wheel and mouse events dispatched at the window, a
//! real shell (or a stand-in full-screen program) behind the terminal.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, AppContext, Entity, Focusable, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, ScrollDelta,
    ScrollEvent, Size, point, px, size,
};
use kiln_core::layout::{Axis, TabSpec};
use kiln_core::terminal::TerminalHandle;
use kiln_core::terminal::row_map::RowMap;
use kiln_core::windows::MAIN_WINDOW;

use super::sessions::screen_rows;
use super::{Harness, LOADED_TIMEOUT};
use crate::terminal_view::TerminalView;

/// Stops the header poll from overwriting the Claude flag a test sets: the stand-in program is
/// not Claude in the process list.
fn hold_claude(h: &mut Harness) {
    let area = super::sessions::area(h);
    h.cx.update(|cx| area.update(cx, |a, _| a.claude_held = true));
}

/// Opens a tab and returns its view and terminal once it has been laid out.
pub(super) fn open(
    h: &mut Harness,
    spec: Option<TabSpec>,
) -> (Entity<TerminalView>, TerminalHandle) {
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

pub(super) fn send(h: &mut Harness, event: PlatformInput) {
    h.update(|window, cx| window.dispatch_event(event, cx));
    h.settle();
}

/// Three lines of a mouse wheel notch, as Windows reports it (Shift moves it to the x axis).
pub(super) fn wheel(h: &mut Harness, position: Point<Pixels>, lines: f32, shift: bool) {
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

pub(super) fn drag_to(h: &mut Harness, position: Point<Pixels>) {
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

/// At `let print = if cfg!(windows)`: The shell then waits for input: a newline or prompt still on
/// its way after the last row would add a line of history under the scrolled view.
///
/// At `if cfg!(unix)`: Typed before the prompt, the line would be echoed twice.
#[test]
fn shell_scrollback_by_wheel_and_scrollbar() {
    let mut h = Harness::new("scroll-shell");
    h.limit = LOADED_TIMEOUT;
    h.open_workspace();
    let cwd = h.neutral().to_path_buf();
    let area = super::sessions::area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    let (view, t) = open(&mut h, None);
    assert!(
        view.read_with(&h.cx, |v, _| v.thumb().is_none()),
        "no history yet"
    );
    let print = if cfg!(windows) {
        "1..200 | % { \"row $_\" }; $null = Read-Host done\r"
    } else {
        "i=1; while [ $i -le 200 ]; do echo \"row $i\"; i=$((i+1)); done; printf done:; read x\r"
    };
    if cfg!(unix) {
        h.wait_for("the prompt", |_| t.with_model(|m| m.has_line_anywhere("$")));
    }
    t.write(print.as_bytes());
    h.wait_for("200 lines", |_| {
        if cfg!(windows) {
            t.with_model(|m| m.has_line_anywhere("done:"))
        } else {
            screen_rows(&t).iter().any(|r| r.trim() == "done:")
        }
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
///
/// At `t.write(b"1..200 | % { \"row $_\" }; $null = …`: The shell then waits for input, so no late
/// line lands under the scrolled view.
#[cfg(windows)]
#[test]
fn shift_wheel_scrolls_kiln_while_the_program_reads_the_mouse() {
    let mut h = Harness::new("scroll-shift");
    h.open_workspace();
    let (view, t) = open(&mut h, None);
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

/// Claude's prompt as it draws it: conversation, then the box with `draft` and the footer. The
/// cursor ends after the draft.
fn prompt_screen(cols: usize, draft: &str) -> String {
    let rule = "─".repeat(cols);
    let history: String = (0..100).map(|i| format!("row {i}\r\n")).collect();
    let back = format!("\x1b[2A\r\x1b[{}C", 2 + draft.chars().count());
    format!("\x1b[2J\x1b[H\x1b[?25h{history}{rule}\r\n❯ {draft}\r\n{rule}\r\n  footer{back}")
}

/// A tab that stands in for Claude Code: it prints `ready` and waits.
fn waiting_tab() -> TabSpec {
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        (
            "powershell.exe",
            &["-NoProfile", "-Command", "'ready'; Start-Sleep 600"],
        )
    } else {
        ("/bin/sh", &["-c", "stty -echo; echo ready; sleep 600"])
    };
    TabSpec {
        title: "claude".into(),
        program: Some(program.into()),
        args: args.iter().map(|a| (*a).to_string()).collect(),
        ..TabSpec::default()
    }
}

/// Waits until [`waiting_tab`] has written all it will: `ready` and the newline after it. A
/// screen fed to the model before that newline arrives (ConPTY can send it in a later read)
/// would have its cursor moved down by it.
fn wait_until_waiting(h: &mut Harness, t: &TerminalHandle) {
    h.wait_for("the program", |_| {
        t.with_model(|m| {
            let cursor = m.term().grid().cursor.point;
            cursor.column.0 == 0
                && cursor.line.0 > 0
                && m.line_text(cursor.line.0 - 1).contains("ready")
        })
    });
    h.settle();
}

/// With the prompt pinned, the pointer finds what is drawn under it: nothing on the blank rows
/// above the rule, and after a scroll what is there now.
#[test]
fn pointer_over_a_pinned_view_finds_what_is_there() {
    let mut h = Harness::new("scroll-pinned-pointer");
    h.open_workspace();
    let folder = std::path::absolute(&h.root).expect("a folder");
    std::fs::write(folder.join("note.txt"), "").expect("a file");
    let spec = TabSpec {
        cwd: Some(folder),
        ..waiting_tab()
    };
    let (view, t) = open(&mut h, Some(spec));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let cols = t.with_model(|m| m.size().cols);
    // The last row of history names the file, and ten blank rows follow the footer.
    let screen = format!(
        "{}{}\x1b[10A\r\x1b[2C",
        prompt_screen(cols, "").replace("row 99\r\n", "note.txt\r\n"),
        "\r\n".repeat(10)
    );
    let show = |h: &mut Harness, text: &str| {
        t.set_claude_seen(true);
        t.with_model(|m| m.feed(text.as_bytes()));
        view.update(&mut h.cx, |v, cx| v.output_arrived(cx));
        h.settle();
    };
    show(&mut h, &screen);
    t.with_model(|m| m.scroll_lines(3));
    show(&mut h, "");

    let pinned = |h: &Harness| view.read_with(&h.cx, |v, _| v.pinned_at());
    let (top, live) = pinned(&h).expect("the box");
    let (x, y, ch) = view.read_with(&h.cx, |v, _| {
        let (y, ch) = v.rows_at();
        (v.origin_x(), y, ch)
    });
    let at = |row: usize| point(x + px(20.0), y + px(ch * (row as f32 + 0.5)));
    let (text_row, blank_row) = (live.start + 2, live.start + 3);
    assert!(blank_row < top, "a blank row above the rule");
    let links = |h: &Harness| view.read_with(&h.cx, |v, _| v.link_rows());
    let hover = |h: &mut Harness, position: Point<Pixels>| {
        t.set_claude_seen(true);
        h.update(|window, cx| {
            let event = MouseMoveEvent {
                position,
                modifiers: Modifiers::secondary_key(cx),
                ..MouseMoveEvent::default()
            };
            window.dispatch_event(PlatformInput::MouseMove(event), cx)
        });
        h.settle();
    };

    hover(&mut h, at(text_row));
    h.wait_for("the link", |h| links(h) == [text_row as i32]);
    hover(&mut h, at(blank_row));
    assert!(links(&h).is_empty(), "nothing on a blank row");
    for click_count in [2, 3] {
        t.set_claude_seen(true);
        send(
            &mut h,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at(blank_row),
                click_count,
                ..MouseDownEvent::default()
            }),
        );
        up(&mut h, at(blank_row));
        let picked = view.read_with(&h.cx, |v, _| v.selection_text());
        assert_eq!(picked, None, "{click_count} clicks on a blank row");
    }

    // A path typed into the prompt stays hovered where it is drawn while the text scrolls.
    t.with_model(|m| m.scroll_to_bottom());
    show(&mut h, &prompt_screen(cols, "note.txt"));
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let over_text = point(gutter.left() - px(100.0), gutter.center().y);
    wheel(&mut h, over_text, 12.0, false);
    let (top, _) = pinned(&h).expect("the box");
    let prompt = [top as i32 + 1];
    hover(&mut h, at(top + 1));
    h.wait_for("the prompt's link", |h| links(h) == prompt);

    t.set_claude_seen(true);
    wheel(&mut h, over_text, 12.0, false);
    assert_eq!(links(&h), prompt, "after a scroll");

    let modifiers = |h: &mut Harness, held: bool| {
        t.set_claude_seen(true);
        h.update(|window, cx| {
            let event = ModifiersChangedEvent {
                modifiers: if held {
                    Modifiers::secondary_key(cx)
                } else {
                    Modifiers::default()
                },
                ..ModifiersChangedEvent::default()
            };
            window.dispatch_event(PlatformInput::ModifiersChanged(event), cx)
        });
        h.settle();
    };
    modifiers(&mut h, false);
    assert!(links(&h).is_empty(), "the key is up");
    wheel(&mut h, over_text, 12.0, false);
    modifiers(&mut h, true);
    h.wait_for("the link again", |h| links(h) == prompt);
    h.finish();
}

/// A tab that stands in for Claude Code and writes the code of each key it reads to `file`.
fn key_logging_tab(file: &std::path::Path) -> TabSpec {
    let file = file.to_str().expect("a UTF-8 path");
    let script = if cfg!(windows) {
        format!(
            "'ready'; while ($true) {{ $k = [Console]::ReadKey($true); \
             [IO.File]::AppendAllText('{file}', \"$([int]$k.KeyChar) \") }}"
        )
    } else {
        format!(
            "stty raw -echo; printf 'ready\\r\\n'; \
             while :; do dd bs=1 count=1 2>/dev/null | od -An -tu1 | tr -d '\\n' >>'{file}'; done"
        )
    };
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("powershell.exe", &["-NoProfile", "-Command"])
    } else {
        ("/bin/sh", &["-c"])
    };
    TabSpec {
        args: args
            .iter()
            .map(|a| (*a).to_string())
            .chain([script])
            .collect(),
        program: Some(program.into()),
        ..waiting_tab()
    }
}

/// Scrolled up in a Claude Session, Ctrl+O goes to the bottom, where its result appears, and
/// Ctrl+U leaves the view where it is, with a pinned prompt and without one.
#[test]
fn ctrl_o_shows_the_bottom_and_ctrl_u_stays() {
    let mut h = Harness::new("scroll-ctrl-keys");
    h.open_workspace();
    let keys = std::path::absolute(&h.root)
        .expect("a folder")
        .join("keys.txt");
    let (view, t) = open(&mut h, Some(key_logging_tab(&keys)));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let feed = |h: &mut Harness, text: String| {
        t.set_claude_seen(true);
        t.with_model(|m| m.feed(text.as_bytes()));
        view.update(&mut h.cx, |v, cx| v.output_arrived(cx));
        h.settle();
    };
    let sent = |h: &mut Harness, codes: &[u8]| {
        h.wait_for("the key at the program", |_| {
            let text = std::fs::read_to_string(&keys).unwrap_or_default();
            text.split_whitespace()
                .map(|c| c.parse::<u8>().expect("a key code"))
                .eq(codes.iter().copied())
        });
    };
    let cols = t.with_model(|m| m.size().cols);
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let over_text = point(gutter.left() - px(100.0), gutter.center().y);
    let offset = || t.with_model(|m| m.display_offset());
    let scroll_up = |h: &mut Harness| {
        t.set_claude_seen(true);
        wheel(h, over_text, 12.0, false);
        assert!(offset() > 0);
        t.set_claude_seen(true);
    };

    feed(&mut h, prompt_screen(cols, ""));
    scroll_up(&mut h);
    assert!(view.read_with(&h.cx, |v, _| v.pinned_at()).is_some());
    let read_at = offset();
    h.press("ctrl-u");
    assert_eq!(offset(), read_at, "Ctrl+U over a pinned prompt");
    sent(&mut h, &[0x15]);
    t.set_claude_seen(true);
    h.press("ctrl-o");
    assert_eq!(offset(), 0, "Ctrl+O over a pinned prompt");
    sent(&mut h, &[0x15, 0x0f]);

    // Without a prompt box nothing is pinned.
    let history: String = (0..100).map(|i| format!("line {i}\r\n")).collect();
    feed(&mut h, format!("\x1b[2J\x1b[H{history}"));
    scroll_up(&mut h);
    assert_eq!(view.read_with(&h.cx, |v, _| v.pinned_at()), None);
    let read_at = offset();
    h.press("ctrl-u");
    assert_eq!(offset(), read_at, "Ctrl+U with nothing pinned");
    sent(&mut h, &[0x15, 0x0f, 0x15]);
    t.set_claude_seen(true);
    h.press("ctrl-o");
    assert_eq!(offset(), 0, "Ctrl+O with nothing pinned");
    sent(&mut h, &[0x15, 0x0f, 0x15, 0x0f]);
    h.finish();
}

/// Scrolled up in a Claude Session, the prompt stays at the bottom: typing and the cursor keys
/// leave the text being read where it is, Enter and Esc on an empty prompt go back down, and a
/// question that appears brings the bottom into view.
#[test]
fn prompt_stays_pinned_while_scrolled_up() {
    let mut h = Harness::new("scroll-pinned");
    h.open_workspace();
    let (view, t) = open(&mut h, Some(waiting_tab()));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let feed = |h: &mut Harness, text: String| {
        t.set_claude_seen(true);
        t.with_model(|m| m.feed(text.as_bytes()));
        view.update(&mut h.cx, |v, cx| v.output_arrived(cx));
        h.settle();
    };
    let cols = t.with_model(|m| m.size().cols);
    feed(&mut h, prompt_screen(cols, ""));
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let over_text = point(gutter.left() - px(100.0), gutter.center().y);
    let offset = || t.with_model(|m| m.display_offset());
    let top = || t.with_model(|m| m.visible_top_line());
    let pinned = |h: &Harness| view.read_with(&h.cx, |v, _| v.pinned_at());
    assert_eq!(pinned(&h), None, "at the bottom there is nothing to pin");

    wheel(&mut h, over_text, 12.0, false);
    let (read_at, read) = (offset(), top());
    let (row, live) = pinned(&h).expect("the box");
    assert_eq!(live.len(), 4, "two rules, the prompt and the footer");

    t.set_claude_seen(true);
    h.type_text("draft");
    h.press("left");
    assert_eq!((offset(), top()), (read_at, read.clone()), "typing");

    let (y, ch) = view.read_with(&h.cx, |v, _| v.rows_at());
    let x = view.read_with(&h.cx, |v, _| v.origin_x());
    let footer = y + px(ch * (row as f32 + 3.5));
    down(&mut h, point(x + px(1.0), footer));
    drag_to(&mut h, point(x + px(200.0), y));
    up(&mut h, point(x + px(200.0), y));
    let picked = view
        .read_with(&h.cx, |v, _| v.selection_text())
        .expect("a selection");
    assert!(!picked.contains("row "), "{picked}");
    assert_eq!(offset(), read_at, "a pinned drag does not scroll");

    t.set_claude_seen(true);
    h.press("enter");
    assert_eq!(offset(), 0, "Enter submits");

    feed(&mut h, prompt_screen(cols, ""));
    wheel(&mut h, over_text, 12.0, false);
    assert!(offset() > 0);
    t.set_claude_seen(true);
    h.press("escape");
    assert_eq!(offset(), 0, "Esc on an empty prompt");

    feed(&mut h, prompt_screen(cols, "kept"));
    wheel(&mut h, over_text, 12.0, false);
    let read_at = offset();
    t.set_claude_seen(true);
    h.press("escape");
    assert_eq!(offset(), read_at, "Esc on a prompt with text");

    // Eight blank rows under the footer, and a scroll so small that the box is still in view.
    let blank = "\r\n".repeat(10);
    let under = format!("{}{blank}\x1b[10A\r\x1b[2C", prompt_screen(cols, ""));
    t.with_model(|m| m.scroll_to_bottom());
    feed(&mut h, under);
    t.with_model(|m| m.scroll_lines(3));
    view.update(&mut h.cx, |v, cx| v.output_arrived(cx));
    h.settle();
    let (row, _) = pinned(&h).expect("the box");
    let footer = y + px(ch * (row as f32 + 3.5));
    down(&mut h, point(x + px(200.0), footer));
    drag_to(&mut h, point(x + px(1.0), y));
    up(&mut h, point(x + px(1.0), y));
    let picked = view
        .read_with(&h.cx, |v, _| v.selection_text())
        .expect("a selection");
    assert!(picked.contains('❯'), "{picked}");
    assert!(!picked.contains("row "), "{picked}");
    assert_eq!(offset(), 3, "a pinned drag does not scroll");

    let dialog = "\x1b[?25l\x1b[2J\x1b[H Do it?\r\n ❯ 1. Yes\r\n esc to cancel";
    feed(&mut h, dialog.to_string());
    assert_eq!(offset(), 0, "a question");
    wheel(&mut h, over_text, 12.0, false);
    assert_eq!(pinned(&h), None, "no box while it asks");
    h.finish();
}

/// Claude's prompt area is drawn on the bottom edge and the conversation stays at the top; a
/// shell draws the same screen as the terminal has it.
#[test]
fn claudes_prompt_area_is_drawn_on_the_bottom_edge() {
    let mut h = Harness::new("scroll-prompt-area");
    h.open_workspace();
    let (view, t) = open(&mut h, Some(waiting_tab()));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let (cols, rows) = t.with_model(|m| (m.size().cols, m.size().lines));
    let rows = i32::try_from(rows).unwrap();
    let rule = "─".repeat(cols);
    let screen = format!(
        "\x1b[2J\x1b[3J\x1b[H\x1b[?25hwelcome\r\n\r\n{rule}\r\n❯ \r\n{rule}\r\n  footer\x1b[2A\r\x1b[2C"
    );
    let placed = |h: &Harness| view.read_with(&h.cx, |v, _| v.placed());

    t.set_claude_seen(true);
    feed(&mut h, &view, &t, &screen);
    let map = placed(&h);
    assert_eq!(map.row(5), rows - 1, "the footer is on the last row");
    assert_eq!(map.row(0), 0, "the conversation stays at the top");
    assert_eq!(map.line(2), None, "the empty rows are above the box");

    t.set_claude_seen(false);
    feed(&mut h, &view, &t, "");
    assert_eq!(placed(&h), RowMap::default(), "a shell");
    h.finish();
}

/// With the empty rows above Claude's prompt area, selection, links, the cursor click and mouse
/// reports reach the row that is drawn under the pointer, and the empty rows ignore clicks.
#[test]
fn pointing_hits_the_drawn_row_around_the_empty_rows() {
    let mut h = Harness::new("scroll-prompt-area-pointing");
    h.open_workspace();
    let folder = std::path::absolute(&h.root).expect("a folder");
    std::fs::write(folder.join("note.txt"), "").expect("a file");
    let spec = TabSpec {
        cwd: Some(folder),
        ..waiting_tab()
    };
    let (view, t) = open(&mut h, Some(spec));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let (cols, rows) = t.with_model(|m| (m.size().cols, m.size().lines));
    let rule = "─".repeat(cols);
    // Six lines: two of conversation, then the box and the mode line.
    let screen = format!(
        "\x1b[2J\x1b[3J\x1b[H\x1b[?25halpha one\r\nbravo two\r\n{rule}\r\n❯ draft here\r\n{rule}\r\n  footer note.txt\x1b[2A\r\x1b[12C"
    );
    t.set_claude_seen(true);
    feed(&mut h, &view, &t, &screen);
    let (mode_row, draft_row, empty_row) = (rows - 1, rows - 3, rows / 2);

    let (x, y, ch) = view.read_with(&h.cx, |v, _| {
        let (y, ch) = v.rows_at();
        (v.origin_x(), y, ch)
    });
    let cell = view.read_with(&h.cx, |v, _| v.gutter().left() - x) / cols as f32;
    // `half` 0.25 is the left half of the cell, 0.75 the right one.
    let at = |col: usize, half: f32, row: usize| {
        point(
            x + cell * (col as f32 + half),
            y + px(ch * (row as f32 + 0.5)),
        )
    };
    let press = |h: &mut Harness, position: Point<Pixels>, click_count: usize| {
        send(
            h,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count,
                ..MouseDownEvent::default()
            }),
        );
        h.settle();
    };
    let double = |h: &mut Harness, position: Point<Pixels>| {
        press(h, position, 2);
        up(h, position);
    };
    let drag = |h: &mut Harness, from: Point<Pixels>, to: Point<Pixels>| {
        press(h, from, 1);
        drag_to(h, to);
        up(h, to);
        h.settle();
    };
    let selected = |h: &Harness| view.read_with(&h.cx, |v, _| v.selection_text());

    double(&mut h, at(0, 0.25, 0));
    assert_eq!(selected(&h).as_deref(), Some("alpha"), "above the gap");
    double(&mut h, at(2, 0.25, mode_row));
    assert_eq!(selected(&h).as_deref(), Some("footer"), "below the gap");
    double(&mut h, at(2, 0.25, empty_row));
    press(&mut h, at(5, 0.25, empty_row), 1);
    up(&mut h, at(5, 0.25, empty_row));
    assert_eq!(selected(&h).as_deref(), Some("footer"), "an empty row");

    let top = "alpha one\nbravo two";
    let area = format!("{rule}\n❯ draft here\n{rule}\n  footer note.txt");
    drag(&mut h, at(0, 0.25, 0), at(cols - 1, 0.75, mode_row));
    assert_eq!(selected(&h), Some(format!("{top}\n{area}")), "across");
    drag(&mut h, at(0, 0.25, 0), at(3, 0.25, empty_row));
    assert_eq!(selected(&h).as_deref(), Some(top), "down into the gap");
    drag(&mut h, at(cols - 1, 0.75, mode_row), at(3, 0.25, empty_row));
    assert_eq!(selected(&h), Some(area), "up into the gap");

    let secondary = |h: &mut Harness, position: Point<Pixels>| {
        h.update(|window, cx| {
            let modifiers = Modifiers::secondary_key(cx);
            let event = MouseMoveEvent {
                position,
                modifiers,
                ..MouseMoveEvent::default()
            };
            window.dispatch_event(PlatformInput::MouseMove(event), cx);
            let event = MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers,
                click_count: 1,
                ..MouseDownEvent::default()
            };
            window.dispatch_event(PlatformInput::MouseDown(event), cx)
        });
        up(h, position);
        h.settle();
    };
    let link = |h: &Harness| view.read_with(&h.cx, |v, _| v.link_rows());
    let name = at(11, 0.25, mode_row);
    h.update(|window, cx| {
        let event = MouseMoveEvent {
            position: name,
            modifiers: Modifiers::secondary_key(cx),
            ..MouseMoveEvent::default()
        };
        window.dispatch_event(PlatformInput::MouseMove(event), cx)
    });
    h.wait_for("the link", |h| !link(h).is_empty());
    assert_eq!(link(&h), vec![i32::try_from(mode_row).unwrap()]);

    secondary(&mut h, at(2, 0.25, draft_row));
    assert_eq!(
        view.read_with(&h.cx, |v, _| v.moved.clone()),
        b"\x1b[D".repeat(10),
        "the cursor goes to the start of the draft"
    );

    feed(&mut h, &view, &t, "\x1b[?1000h\x1b[?1006h");
    let reported = |h: &Harness| view.read_with(&h.cx, |v, _| v.reported_cell());
    press(&mut h, at(4, 0.25, empty_row), 1);
    up(&mut h, at(4, 0.25, empty_row));
    assert_eq!(reported(&h), None, "an empty row is not reported");
    press(&mut h, at(4, 0.25, mode_row), 1);
    up(&mut h, at(4, 0.25, mode_row));
    assert_eq!(reported(&h), Some((4, 5)), "the mode line");
    press(&mut h, at(1, 0.25, 1), 1);
    up(&mut h, at(1, 0.25, 1));
    assert_eq!(reported(&h), Some((1, 1)), "above the gap");
    h.finish();
}

/// Ctrl+click (Cmd+click) on a character of Claude's prompt sends the arrows that lead there,
/// scrolled up or not; anywhere else it sends nothing.
#[test]
fn a_secondary_click_in_the_prompt_moves_the_cursor() {
    let mut h = Harness::new("scroll-prompt-click");
    h.open_workspace();
    let (view, t) = open(&mut h, Some(waiting_tab()));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let cols = t.with_model(|m| m.size().cols);
    t.set_claude_seen(true);
    t.with_model(|m| m.feed(prompt_screen(cols, "hello there").as_bytes()));
    view.update(&mut h.cx, |v, cx| v.output_arrived(cx));
    h.settle();

    let (x, y, ch) = view.read_with(&h.cx, |v, _| {
        let (y, ch) = v.rows_at();
        (v.origin_x(), y, ch)
    });
    // The cursor's row is the one of the draft; the footer is two below it.
    let draft = t.with_model(|m| m.term().grid().cursor.point.line.0) as f32;
    let cell = view.read_with(&h.cx, |v, _| v.gutter().left() - x) / cols as f32;
    let at = |col: f32, row: f32| point(x + cell * (col + 0.5), y + px(ch * (row + 0.5)));
    let click = |h: &mut Harness, position: Point<Pixels>| {
        t.set_claude_seen(true);
        h.update(|window, cx| {
            let event = MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::secondary_key(cx),
                click_count: 1,
                ..MouseDownEvent::default()
            };
            window.dispatch_event(PlatformInput::MouseDown(event), cx)
        });
        up(h, position);
        h.settle();
    };
    let moved = |h: &Harness| view.read_with(&h.cx, |v, _| v.moved.clone());

    click(&mut h, at(0.0, draft));
    click(&mut h, at(4.0, draft + 2.0));
    assert!(moved(&h).is_empty(), "outside the text");
    click(&mut h, at(2.0, draft));
    let seen = std::cell::RefCell::new(Vec::new());
    h.wait_for_or(
        "the arrows",
        |h| {
            *seen.borrow_mut() = moved(h);
            *seen.borrow() == b"\x1b[D".repeat(11)
        },
        || {
            let screen = t.with_model(|m| {
                let lines: Vec<String> = (0..m.size().lines)
                    .map(|line| m.line_text(line as i32))
                    .collect();
                format!(
                    "cursor {:?}\n{}",
                    m.term().grid().cursor.point,
                    lines.join("\n")
                )
            });
            format!(
                ": moved {:?}, alive {}, runs Claude {}, {screen}",
                String::from_utf8_lossy(&seen.borrow()),
                t.is_alive(),
                t.runs_claude()
            )
        },
    );
    h.finish();
}

fn shell_with_history(name: &str) -> (Harness, Entity<TerminalView>, TerminalHandle) {
    let mut h = Harness::new(name);
    h.open_workspace();
    let cwd = h.neutral().to_path_buf();
    let area = super::sessions::area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    let (view, t) = open(&mut h, None);
    let print = if cfg!(windows) {
        "1..200 | % { \"row $_\" }; $null = Read-Host done\r"
    } else {
        "i=1; while [ $i -le 200 ]; do echo \"row $i\"; i=$((i+1)); done; printf done:; read x\r"
    };
    if cfg!(unix) {
        h.wait_for("the prompt", |_| t.with_model(|m| m.has_line_anywhere("$")));
    }
    t.write(print.as_bytes());
    h.wait_for("200 lines", |_| {
        t.with_model(|m| m.has_line_anywhere("done:"))
    });
    (h, view, t)
}

fn over_text(h: &Harness, view: &Entity<TerminalView>) -> Point<Pixels> {
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    point(gutter.left() - px(100.0), gutter.center().y)
}

pub(super) fn feed(h: &mut Harness, view: &Entity<TerminalView>, t: &TerminalHandle, text: &str) {
    t.with_model(|m| m.feed(text.as_bytes()));
    view.update(&mut h.cx, |v, cx| v.output_arrived(cx));
    h.settle();
}

fn jump(h: &Harness, view: &Entity<TerminalView>) -> Option<bool> {
    view.read_with(&h.cx, |v, _| v.jump())
}

#[test]
fn scrolling_up_shows_the_jump_button_and_the_bottom_hides_it() {
    let (mut h, view, t) = shell_with_history("jump-shows");
    assert_eq!(jump(&h, &view), None);
    let at = over_text(&h, &view);
    wheel(&mut h, at, 3.0, false);
    assert_eq!(jump(&h, &view), Some(false));
    wheel(&mut h, at, -3.0, false);
    assert_eq!(t.with_model(|m| m.display_offset()), 0);
    assert_eq!(jump(&h, &view), None);
    h.finish();
}

#[test]
fn new_output_marks_the_button_and_the_text_stays() {
    let (mut h, view, t) = shell_with_history("jump-marks");
    let at = over_text(&h, &view);
    wheel(&mut h, at, 3.0, false);
    let top = t.with_model(|m| m.visible_top_line());
    feed(&mut h, &view, &t, "\r\none\r\ntwo\r\nthree\r\nfour\r\nfive");
    assert_eq!(jump(&h, &view), Some(true));
    assert_eq!(t.with_model(|m| m.visible_top_line()), top);
    h.finish();
}

#[test]
fn a_click_jumps_down_and_the_terminal_keeps_the_keyboard() {
    let (mut h, view, t) = shell_with_history("jump-click");
    let at = over_text(&h, &view);
    wheel(&mut h, at, 12.0, false);
    let words = point(view.read_with(&h.cx, |v, _| v.origin_x()) + px(2.0), at.y);
    down(&mut h, words);
    drag_to(&mut h, point(words.x + px(60.0), words.y));
    up(&mut h, point(words.x + px(60.0), words.y));
    let picked = view
        .read_with(&h.cx, |v, _| v.selection_text())
        .expect("a selection");
    assert_eq!(jump(&h, &view), Some(false));
    h.update(|window, cx| window.blur(cx));
    h.settle();
    let button = view.read_with(&h.cx, |v, _| v.jump_bounds()).center();
    down(&mut h, button);
    up(&mut h, button);
    assert_eq!(t.with_model(|m| m.display_offset()), 0);
    assert!(h.update(|window, cx| view.read(cx).focus_handle(cx).is_focused(window)));
    assert_eq!(jump(&h, &view), None);
    assert_eq!(
        view.read_with(&h.cx, |v, _| v.selection_text()),
        Some(picked)
    );
    h.finish();
}

#[test]
fn the_button_sits_above_the_pinned_prompt() {
    let mut h = Harness::new("jump-pinned");
    h.open_workspace();
    let (view, t) = open(&mut h, Some(waiting_tab()));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let cols = t.with_model(|m| m.size().cols);
    t.set_claude_seen(true);
    feed(&mut h, &view, &t, &prompt_screen(cols, ""));
    t.with_model(|m| m.scroll_lines(12));
    t.set_claude_seen(true);
    feed(&mut h, &view, &t, "");
    let (top, _) = view
        .read_with(&h.cx, |v, _| v.pinned_at())
        .expect("the box");
    let (y, ch) = view.read_with(&h.cx, |v, _| v.rows_at());
    let gutter = view.read_with(&h.cx, |v, _| v.gutter());
    let button = view.read_with(&h.cx, |v, _| v.jump_bounds());
    assert_eq!(button.size, size(px(28.0), px(28.0)));
    assert_eq!(button.bottom(), y + px(top as f32 * ch) - px(8.0));
    assert_eq!(button.right(), gutter.left() - px(8.0));
    h.finish();
}

#[test]
fn a_wheel_passes_the_jump_button_and_a_press_does_not() {
    let (mut h, view, t) = shell_with_history("jump-through");
    let at = over_text(&h, &view);
    wheel(&mut h, at, 3.0, false);
    let button = view.read_with(&h.cx, |v, _| v.jump_bounds()).center();
    let before = t.with_model(|m| m.display_offset());
    wheel(&mut h, button, 3.0, false);
    let after = t.with_model(|m| m.display_offset());
    assert!(after > before, "{after} <= {before}");
    let left = point(
        view.read_with(&h.cx, |v, _| v.origin_x()) + px(2.0),
        button.y,
    );
    down(&mut h, button);
    drag_to(&mut h, left);
    up(&mut h, left);
    assert_eq!(view.read_with(&h.cx, |v, _| v.selection_text()), None);
    assert_eq!(t.with_model(|m| m.display_offset()), after);
    h.finish();
}

#[test]
fn a_new_view_of_a_scrolled_up_claude_never_covers_the_prompt() {
    let mut h = Harness::new("jump-new-view");
    h.open_workspace();
    let (view, t) = open(&mut h, Some(waiting_tab()));
    hold_claude(&mut h);
    wait_until_waiting(&mut h, &t);
    let cols = t.with_model(|m| m.size().cols);
    t.set_claude_seen(true);
    feed(&mut h, &view, &t, &prompt_screen(cols, ""));
    t.with_model(|m| m.scroll_lines(12));
    let bounds = view.read_with(&h.cx, |v, _| {
        let gutter = v.gutter();
        size(gutter.right() - v.origin_x(), gutter.size.height)
    });
    let (window, second) = second_view(&mut h, &t, bounds);
    let first_frame = second.read_with(&h.cx, |v, _| v.jump_bounds());
    assert_eq!(first_frame, Default::default());
    assert_eq!(next_frame(&mut h, window), 1);
    let (top, _) = second
        .read_with(&h.cx, |v, _| v.pinned_at())
        .expect("the box");
    let (y, ch) = second.read_with(&h.cx, |v, _| v.rows_at());
    let button = second.read_with(&h.cx, |v, _| v.jump_bounds());
    assert_eq!(button.bottom(), y + px(top as f32 * ch) - px(8.0));
    h.finish();
}

#[test]
fn a_view_with_no_height_asks_for_no_more_frames() {
    let (mut h, view, t) = shell_with_history("jump-flat");
    let at = over_text(&h, &view);
    wheel(&mut h, at, 3.0, false);
    let width = view.read_with(&h.cx, |v, _| v.gutter().right() - v.origin_x());
    let (window, second) = second_view(&mut h, &t, size(width, px(0.0)));
    assert!(t.with_model(|m| m.display_offset()) > 0);
    assert_eq!(next_frame(&mut h, window), 1);
    assert_eq!(next_frame(&mut h, window), 0);
    assert_eq!(
        second.read_with(&h.cx, |v, _| v.jump_bounds()),
        Default::default()
    );
    h.finish();
}

fn second_view(
    h: &mut Harness,
    t: &TerminalHandle,
    bounds: Size<Pixels>,
) -> (AnyWindowHandle, Entity<TerminalView>) {
    let pasted = h.neutral().to_path_buf();
    let slot = Rc::new(RefCell::new(None));
    let (out, handle) = (slot.clone(), t.clone());
    let window =
        h.cx.open_window(bounds, move |_, cx| {
            let view = cx.new(|cx| TerminalView::new(handle, pasted, cx));
            *out.borrow_mut() = Some(view.clone());
            view
        })
        .expect("a second window");
    let view = slot.borrow_mut().take().expect("the second view");
    (window.into(), view)
}

/// Delivers the frames the window asked for, draws, and says how many were asked for.
fn next_frame(h: &mut Harness, window: AnyWindowHandle) -> usize {
    let asked =
        h.cx.update_window(window, |_, window, cx| window.simulate_next_frame(cx))
            .expect("window is open");
    h.cx.run_until_parked();
    h.cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))
        .expect("window is open");
    asked
}

#[test]
fn a_full_screen_program_has_no_jump_button() {
    let (mut h, view, t) = shell_with_history("jump-alt");
    let at = over_text(&h, &view);
    wheel(&mut h, at, 3.0, false);
    assert_eq!(jump(&h, &view), Some(false));
    feed(&mut h, &view, &t, "\x1b[?1049h");
    wheel(&mut h, at, 3.0, false);
    assert_eq!(jump(&h, &view), None);
    h.finish();
}
