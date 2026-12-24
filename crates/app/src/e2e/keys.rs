//! Text that reaches a terminal of the real app once: typed keys, dead keys and AltGr, and what an
//! IME composes, commits or cancels, with a real shell behind it.

use gpui::{EntityInputHandler as _, KeyDownEvent, Keystroke, PlatformInput};
use kiln_core::windows::MAIN_WINDOW;

use super::Harness;

#[test]
fn text_is_typed_once_and_unfinished_text_is_not_sent() {
    let mut h = Harness::new("keys");
    h.open_workspace();
    let area = h
        .view
        .read_with(&h.cx, |v, _| v.terminals().cloned())
        .expect("terminal area");
    h.cx.update(|cx| area.update(cx, |a, cx| a.new_tab(MAIN_WINDOW, cx)));
    h.settle();
    let (view, t) = area.read_with(&h.cx, |a, _| {
        let id = a.active_terminal(MAIN_WINDOW).expect("a tab");
        (
            a.terminal_view(id).expect("view"),
            a.terminal(id).expect("terminal"),
        )
    });
    t.write(b"echo ready\r");
    h.wait_for("the prompt", |_| {
        t.with_model(|m| m.has_line_anywhere("ready"))
    });
    h.settle();
    let has = |text: &str| t.with_model(|m| super::clipboard::screen(m).contains(text));

    h.type_text("echo a");
    // A dead key, as GPUI reports it on Windows: left to the platform, so nothing is sent.
    let dead = PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            key: "^".to_owned(),
            key_char: Some("^".to_owned()),
            ..Keystroke::default()
        },
        is_held: false,
        prefer_character_input: true,
    });
    h.update(|window, cx| window.dispatch_event(dead, cx));
    h.settle();

    let v = view.clone();
    h.update(|window, cx| {
        v.update(cx, |v, cx| {
            v.replace_and_mark_text_in_range(None, "zz", None, window, cx);
        })
    });
    h.settle();
    assert_eq!(view.read_with(&h.cx, |v, _| v.composing().to_owned()), "zz");
    let v = view.clone();
    h.update(|window, cx| v.update(cx, |v, cx| v.replace_text_in_range(None, "", window, cx)));
    assert_eq!(view.read_with(&h.cx, |v, _| v.composing().to_owned()), "");

    let v = view.clone();
    h.update(|window, cx| {
        v.update(cx, |v, cx| {
            v.replace_and_mark_text_in_range(None, "s", None, window, cx);
            v.replace_text_in_range(None, "\u{df}", window, cx);
        })
    });
    h.type_text("b");
    h.wait_for("the typed line", |_| has("echo a\u{df}b"));
    for twice in ["aa\u{df}", "\u{df}\u{df}", "bb", "zz", "^"] {
        assert!(!has(twice), "{twice:?} reached the shell");
    }
}
