//! Find in a terminal through the real app: the key, the bar, and a real shell behind it.

use super::sessions::screen_rows;
use super::{Harness, LOADED_TIMEOUT};
use crate::terminal_view::TerminalView;
use gpui::{Entity, Focusable};

pub(super) const FIND: &str = if cfg!(target_os = "macos") {
    "cmd-f"
} else {
    "ctrl-shift-f"
};

fn says(h: &mut Harness, view: &Entity<TerminalView>) -> Option<String> {
    view.read_with(&h.cx, |v, _| v.find_text())
}

fn has_keys(h: &mut Harness, view: &Entity<TerminalView>) -> bool {
    let view = view.clone();
    h.update(|window, cx| view.focus_handle(cx).is_focused(window))
}

/// At `let cwd = h.neutral().to_path_buf();`: The header draws the folder and its branch: neither
/// may be the checkout's.
///
/// At `let print = if cfg!(windows)`: The typed line must not hold the word looked for.
///
/// At `h.press(FIND);`: Output while the bar is open is counted, and the current match stays.
///
/// At `if cfg!(unix)`: Typed before the prompt, the line would be echoed twice.
///
/// At `h.screenshot_pending("find");`: Last: a screenshot takes the focus away.
#[test]
fn find_steps_through_matches_and_closes() {
    let mut h = Harness::new("find");
    h.limit = LOADED_TIMEOUT;
    h.open_workspace();
    let cwd = h.neutral().to_path_buf();
    let area = super::sessions::area(&mut h);
    h.cx.update(|cx| area.update(cx, |a, _| a.set_cwd(cwd)));
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(kiln_core::windows::MAIN_WINDOW, cx)));
    h.settle();
    let (view, t) = area.read_with(&h.cx, |a, _| {
        let id = a
            .active_terminal(kiln_core::windows::MAIN_WINDOW)
            .expect("a tab");
        (
            a.terminal_view(id).expect("view"),
            a.terminal(id).expect("terminal"),
        )
    });
    let print = if cfg!(windows) {
        "1..200 | % { \"nee\" + \"dle $_\" }; $null = Read-Host done\r"
    } else {
        "i=1; while [ $i -le 200 ]; do echo \"nee\"\"dle $i\"; i=$((i+1)); done; printf done:; read x\r"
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

    h.press(FIND);
    assert_eq!(says(&mut h, &view).as_deref(), Some(""));
    assert!(!has_keys(&mut h, &view), "the bar has the keyboard");
    h.type_text("needle");
    assert_eq!(says(&mut h, &view).as_deref(), Some("200 of 200"));
    assert_eq!(t.with_model(|m| m.display_offset()), 0);

    h.press("enter");
    assert_eq!(says(&mut h, &view).as_deref(), Some("199 of 200"));
    h.press("shift-enter");
    h.press("shift-enter");
    assert_eq!(says(&mut h, &view).as_deref(), Some("1 of 200"));
    assert!(
        t.with_model(|m| m.screen_has_line("needle 1")),
        "scrolled to it"
    );
    let offset = t.with_model(|m| m.display_offset());

    h.press("escape");
    assert_eq!(says(&mut h, &view), None);
    assert!(has_keys(&mut h, &view));
    assert_eq!(t.with_model(|m| m.display_offset()), offset);

    h.press(FIND);
    h.type_text("needle");
    h.press("enter");
    t.write(b"\r");
    if cfg!(unix) {
        h.wait_for("the prompt again", |_| {
            screen_rows(&t)
                .iter()
                .rev()
                .find(|r| !r.trim().is_empty())
                .is_some_and(|r| r.trim_end().ends_with('$'))
        });
    }
    let again = if cfg!(windows) {
        "\"nee\" + \"dle more\"\r"
    } else {
        "echo \"nee\"\"dle more\"\r"
    };
    t.write(again.as_bytes());
    h.wait_for("the new match", |h| {
        says(h, &view).as_deref() == Some("199 of 201")
    });
    h.screenshot_pending("find");
    h.finish();
}
