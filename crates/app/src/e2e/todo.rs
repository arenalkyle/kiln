//! The Todo panel, driven by keystrokes over a real `todo.md`.

use std::fs;

use gpui::Entity;
use kiln_core::todo::{self, Band};

use super::Harness;
use crate::todo_panel::TodoPanel;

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
        named(&[("two", Band::High), ("one", Band::Normal)])
    );
    let text = fs::read_to_string(&file).expect("todo.md");
    assert!(text.contains("## High\n\n- [ ] two\n"), "{text}");

    // Into the list: the first item moves down a place and into Normal.
    h.press("escape");
    h.press("down");
    h.press("alt-down");
    assert_eq!(
        open_items(&mut h, &panel),
        named(&[("two", Band::Normal), ("one", Band::Normal)])
    );
    h.press("alt-down");
    assert_eq!(
        open_items(&mut h, &panel),
        named(&[("one", Band::Normal), ("two", Band::Normal)])
    );

    h.press("space");
    assert_eq!(open_items(&mut h, &panel), named(&[("one", Band::Normal)]));
    h.press("down");
    h.press("delete");
    assert!(open_items(&mut h, &panel).is_empty());
    h.press(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    assert_eq!(open_items(&mut h, &panel), named(&[("one", Band::Normal)]));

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
