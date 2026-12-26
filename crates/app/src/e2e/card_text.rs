//! Card text is selected by dragging and copied with the copy key or **Copy**; neither answers a
//! card.

use gpui::{ClipboardItem, MouseButton, MouseMoveEvent, Pixels, PlatformInput, Point, point, px};

use super::Harness;
use super::cards::{agent_card, raise, stored};
use super::scroll::{down, up};
use crate::cards_panel::PANEL_WIDTH;

fn drag(h: &mut Harness, from: Point<Pixels>, to: Point<Pixels>) {
    down(h, from);
    let moved = PlatformInput::MouseMove(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        ..MouseMoveEvent::default()
    });
    h.update(|window, cx| window.dispatch_event(moved, cx));
    h.settle();
    up(h, to);
}

fn clear_clipboard(h: &mut Harness) {
    h.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
}

fn clipboard(h: &mut Harness) -> String {
    h.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()))
        .unwrap_or_default()
}

/// Drags along each line, inside the option rows too, and copies what each drag selected.
fn sweep(
    h: &mut Harness,
    drags: &[(Pixels, Pixels)],
    height: Pixels,
    copy: &'static str,
) -> Vec<(Pixels, String)> {
    let mut found = Vec::new();
    // Below the title bar, which a drag would move.
    let mut y = px(48.0);
    while y < height - px(10.0) {
        for &(x, end) in drags {
            clear_clipboard(h);
            drag(h, point(x, y), point(end, y));
            // With nothing selected the key would copy a focused card instead.
            if h.update(gpui_base::TextSelection::selected_text).is_empty() {
                continue;
            }
            h.press(copy);
            let text = clipboard(h);
            if !text.is_empty() {
                found.push((y, text));
            }
        }
        y += px(6.0);
    }
    found
}

#[test]
fn card_text_is_selected_and_copied_without_answering() {
    let mut h = Harness::new("card-text");
    let ws = h.open_workspace();
    let mut card = agent_card(&ws, "card-text", "Add the backoff now?", 9);
    card.answer = None;
    card.body_md =
        "Read [the notes](https://example.com) first.\n\n```\nretry --limit 3\n```".to_owned();
    raise(&mut h, &[card]);
    let window = h
        .view
        .read_with(&h.cx, |v, _| v.main_window().cloned())
        .expect("main window");
    let panel = window.read_with(&h.cx, |w, _| w.cards_panel().clone());
    let size = h.update(|window, _| window.viewport_size());
    let left = size.width - px(PANEL_WIDTH);
    // Card text starts at the first, the text of an option row further in, past its radio mark
    // and number.
    let (from_x, row_x, to_x) = (left + px(40.0), left + px(100.0), size.width - px(40.0));
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    // The last ends inside the second of two texts side by side, a row's "Gets".
    let drags = [(from_x, to_x), (row_x, to_x), (row_x, left + px(260.0))];

    let found = sweep(&mut h, &drags, size.height, copy);
    let has =
        |found: &[(Pixels, String)], part: &str| found.iter().any(|(_, text)| text.contains(part));
    for part in ["the backoff", "the notes", "limit 3", "the fixed wait"] {
        assert!(has(&found, part), "{part:?} is not in {found:?}");
    }
    assert!(!has(&found, "faster retries"), "{found:?}");
    let chosen = |h: &Harness| panel.read_with(&h.cx, |p, cx| p.views(cx)[0].chosen.clone());
    assert_eq!(chosen(&h), None);
    assert!(stored(&h, "card-text").is_open());

    // A click without a drag still chooses.
    let (row_y, _) = found
        .iter()
        .find(|(_, text)| text.contains("the fixed wait"))
        .expect("the row");
    // Neither does a drag over the row's blank end, which selects nothing.
    let blank = point(to_x - px(60.0), *row_y);
    drag(&mut h, blank, point(to_x, *row_y));
    assert_eq!(chosen(&h), None);
    let at = point(row_x, *row_y);
    down(&mut h, at);
    up(&mut h, at);
    assert_eq!(chosen(&h).as_deref(), Some("1"));

    // The copy key on the focused card, with nothing selected, copies it all.
    clear_clipboard(&mut h);
    h.press(copy);
    let by_key = clipboard(&mut h);
    assert!(by_key.contains("Add the backoff now?"), "{by_key:?}");

    // The Copy button, on the head line above the title, copies it all and keeps the focus.
    let (title_y, _) = found
        .iter()
        .find(|(_, text)| text.contains("the backoff"))
        .expect("the title");
    let focused = h.update(|window, cx| window.focused(cx));
    assert!(focused.is_some());
    clear_clipboard(&mut h);
    let mut copied = String::new();
    'search: for up_by in (10..50).step_by(8) {
        for in_by in (40..140).step_by(12) {
            let at = point(size.width - px(in_by as f32), *title_y - px(up_by as f32));
            down(&mut h, at);
            up(&mut h, at);
            copied = clipboard(&mut h);
            if !copied.is_empty() {
                break 'search;
            }
        }
    }
    assert!(
        copied.contains("\n\nAdd the backoff now?\n\nRead the notes first.\n\nretry --limit 3"),
        "{copied:?}"
    );
    assert!(
        copied.contains("Add the backoff now\nGives up a small change\nGets fewer retries"),
        "{copied:?}"
    );
    assert!(!copied.contains("example.com"), "{copied:?}");
    assert_eq!(h.update(|window, cx| window.focused(cx)), focused);
    assert!(stored(&h, "card-text").is_open());

    let found = sweep(&mut h, &drags, size.height, copy);
    for part in ["faster retries", "Gets a simple"] {
        assert!(has(&found, part), "{part:?} is not in {found:?}");
    }
    h.finish();
}
