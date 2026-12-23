//! The Todo panel, driven by keystrokes over a real `todo.md`.

use std::fs;

use gpui::{Entity, px};
use kiln_core::todo::{self, Band};

use super::Harness;
use super::sessions::click;
use crate::todo_panel::{TodoPanel, segments};

fn open_panel(h: &mut Harness) -> Entity<TodoPanel> {
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_todo_open(true, window, cx)));
    let panel = h
        .view
        .read_with(&h.cx, |v, _| v.todo_panel().cloned())
        .expect("todo panel");
    h.wait_for("the list", |h| panel.read_with(&h.cx, |p, _| p.settled()));
    panel
}

/// The open items as shown, once everything is written.
fn open_items(h: &mut Harness, panel: &Entity<TodoPanel>) -> Vec<(String, Band)> {
    h.wait_for("the writes", |h| panel.read_with(&h.cx, |p, _| p.settled()));
    panel.read_with(&h.cx, |p, _| {
        p.doc()
            .open()
            .into_iter()
            .map(|i| (i.text().to_owned(), i.band))
            .collect()
    })
}

fn named(items: &[(&str, Band)]) -> Vec<(String, Band)> {
    items.iter().map(|(t, b)| ((*t).to_owned(), *b)).collect()
}

#[test]
fn todo_list_by_keyboard_and_from_outside() {
    let mut h = Harness::new("todo-keys");
    let ws = h.open_workspace();
    let panel = open_panel(&mut h);
    let file = todo::path(&ws);

    // The quick-add line keeps the focus from one item to the next.
    h.type_text("one");
    h.press("enter");
    h.type_text("two !high");
    h.press("enter");
    assert_eq!(
        open_items(&mut h, &panel),
        named(&[("two", Band::High), ("one", Band::Medium)])
    );
    let text = fs::read_to_string(&file).expect("todo.md");
    assert!(text.contains("## High\n\n- [ ] two\n"), "{text}");

    // Into the list: the first item moves down a place and into Medium.
    h.press("escape");
    h.press("down");
    h.press("alt-down");
    assert_eq!(
        open_items(&mut h, &panel),
        named(&[("two", Band::Medium), ("one", Band::Medium)])
    );
    h.press("alt-down");
    assert_eq!(
        open_items(&mut h, &panel),
        named(&[("one", Band::Medium), ("two", Band::Medium)])
    );

    h.press("space");
    assert_eq!(open_items(&mut h, &panel), named(&[("one", Band::Medium)]));
    h.press("down");
    h.press("delete");
    assert!(open_items(&mut h, &panel).is_empty());
    h.press(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(open_items(&mut h, &panel), named(&[("one", Band::Medium)]));

    // Another program adds a line; the panel picks it up and keeps it through its own writes.
    let text = fs::read_to_string(&file).expect("todo.md");
    fs::write(
        &file,
        text.replace("## Low\n", "## Low\n\n- [ ] from outside\n"),
    )
    .expect("write");
    h.wait_for("the outside item", |h| {
        panel.read_with(&h.cx, |p, _| p.open_count() == 2)
    });
    h.press("space");
    assert_eq!(
        open_items(&mut h, &panel),
        named(&[("from outside", Band::Low)])
    );
    let text = fs::read_to_string(&file).expect("todo.md");
    assert!(text.contains("- [x] one\n- [x] two\n"), "{text}");

    // Editing in place: Enter writes, Escape keeps the old text.
    h.press("down");
    h.press("enter");
    h.type_text("! x");
    h.press("backspace");
    h.press("enter");
    let edited = open_items(&mut h, &panel);
    assert!(
        edited[0].0.contains('!') && edited[0].0.len() == "from outside! ".trim().len(),
        "{edited:?}"
    );
    h.press("enter");
    h.type_text("?");
    h.press("escape");
    assert_eq!(open_items(&mut h, &panel), edited);
    h.finish();
}

#[test]
fn todo_priority_is_chosen_beside_the_quick_add_line() {
    let mut h = Harness::new("todo-priority");
    h.open_workspace();
    let panel = open_panel(&mut h);
    let chosen = |h: &Harness| panel.read_with(&h.cx, |p, _| p.add_band());
    let add = |h: &mut Harness, line: &str| {
        h.type_text(line);
        h.press("enter");
    };
    assert_eq!(chosen(&h), Band::Medium);

    // A click on H, then typing carries on in the line: no `!` needed.
    let high = segments::BOUNDS
        .with_borrow(|b| b[0])
        .expect("the H segment");
    assert!(high.size.width >= px(28.0) && high.size.height >= px(28.0));
    // The line's box is as tall as the selector: a segment and its border.
    let line = segments::LINE.with_borrow(|b| *b).expect("the line");
    assert_eq!(line.size.height, high.size.height + px(2.0));
    click(&mut h, high.center());
    assert_eq!(chosen(&h), Band::High);
    add(&mut h, "urgent");

    // The choice stays; a typed priority wins for its line only.
    add(&mut h, "later !low");
    assert_eq!(chosen(&h), Band::High);
    add(&mut h, "also urgent");

    // Down and Up, stopping at the ends.
    h.press("down");
    h.press("down");
    h.press("down");
    assert_eq!(chosen(&h), Band::Low);
    add(&mut h, "someday");
    h.press("up");
    assert_eq!(chosen(&h), Band::Medium);
    add(&mut h, "soon");
    h.press("up");
    h.press("up");
    assert_eq!(chosen(&h), Band::High);
    assert_eq!(
        open_items(&mut h, &panel),
        named(&[
            ("urgent", Band::High),
            ("also urgent", Band::High),
            ("soon", Band::Medium),
            ("later", Band::Low),
            ("someday", Band::Low),
        ])
    );

    // Closing the panel forgets the choice.
    let view = h.view.clone();
    h.update(|window, cx| view.update(cx, |v, cx| v.set_todo_open(false, window, cx)));
    h.settle();
    open_panel(&mut h);
    assert_eq!(chosen(&h), Band::Medium);
    h.finish();
}
