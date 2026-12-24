#![allow(clippy::unwrap_used)]

use std::fs;

use super::*;

const SAMPLE: &str = "---
tags: [x]
---
# Todo

Some notes of mine.

## High

- [ ] a
  a note under a

## Normal

- [ ] b
- [ ] c

## Someday

- [ ] not an item

## Low

- [ ] d

## Done

- [x] e
";

fn doc() -> TodoDoc {
    TodoDoc::parse(SAMPLE)
}

fn names(items: &[Item]) -> Vec<(&str, Band)> {
    items.iter().map(|i| (i.text(), i.band)).collect()
}

fn key(doc: &TodoDoc, text: &str) -> ItemRef {
    doc.items()
        .into_iter()
        .find(|i| i.text() == text)
        .unwrap()
        .key
}

fn run(doc: &mut TodoDoc, op: Op) -> Outcome {
    doc.apply(&op).unwrap()
}

#[test]
fn parsing_reads_the_four_sections_and_keeps_every_byte() {
    let d = doc();
    assert_eq!(d.text(), SAMPLE);
    assert_eq!(
        names(&d.open()),
        [
            ("a", Band::High),
            ("b", Band::Medium),
            ("c", Band::Medium),
            ("d", Band::Low)
        ]
    );
    assert_eq!(names(&d.done()), [("e", Band::Medium)]);
}

#[test]
fn items_above_the_first_heading_are_medium_and_fences_are_not_read() {
    let d = TodoDoc::parse("- [ ] loose\n```\n- [ ] code\n```\n- not a task\n- [ ] \n");
    assert_eq!(names(&d.items()), [("loose", Band::Medium)]);
}

#[test]
fn adding_to_an_empty_list_writes_the_whole_layout() {
    let mut d = TodoDoc::default();
    run(
        &mut d,
        Op::Add {
            text: "  first\nline ".into(),
            band: Band::Medium,
        },
    );
    assert_eq!(
        d.text(),
        "# Todo\n\n## High\n\n## Medium\n\n- [ ] first line\n\n## Low\n\n## Done\n"
    );
    run(
        &mut d,
        Op::Add {
            text: "urgent".into(),
            band: Band::High,
        },
    );
    assert!(d.text().contains("## High\n\n- [ ] urgent\n\n## Medium"));
    let item = key(&d, "urgent");
    run(&mut d, Op::SetDone { item, done: true });
    assert!(
        d.text().ends_with("## Done\n\n- [x] urgent\n"),
        "{}",
        d.text()
    );
    assert!(
        d.apply(&Op::Add {
            text: " ".into(),
            band: Band::Low
        })
        .is_err()
    );
}

#[test]
fn a_missing_section_is_made_in_its_place() {
    let mut d = TodoDoc::parse("## Low\n\n- [ ] z\n");
    run(
        &mut d,
        Op::Add {
            text: "h".into(),
            band: Band::High,
        },
    );
    assert_eq!(d.text(), "## High\n\n- [ ] h\n\n## Low\n\n- [ ] z\n");
    let z = key(&d, "z");
    run(
        &mut d,
        Op::SetDone {
            item: z,
            done: true,
        },
    );
    assert!(d.text().ends_with("## Done\n\n- [x] z\n"), "{}", d.text());
}

#[test]
fn ticking_moves_to_done_with_its_notes_and_unticking_returns_to_medium() {
    let mut d = doc();
    let a = key(&d, "a");
    let done = run(
        &mut d,
        Op::SetDone {
            item: a,
            done: true,
        },
    )
    .item
    .unwrap();
    assert!(
        d.text()
            .contains("## Done\n\n- [x] a\n  a note under a\n- [x] e\n")
    );
    run(
        &mut d,
        Op::SetDone {
            item: done,
            done: false,
        },
    );
    assert!(d.text().contains("- [ ] c\n- [ ] a\n  a note under a\n"));
    assert!(d.text().contains("## Someday\n\n- [ ] not an item\n"));
}

#[test]
fn moving_changes_the_priority_with_the_place() {
    let mut d = doc();
    let (item, before) = (key(&d, "d"), Some(key(&d, "b")));
    run(
        &mut d,
        Op::Move {
            item,
            band: Band::Medium,
            before,
        },
    );
    assert_eq!(
        names(&d.open()),
        [
            ("a", Band::High),
            ("d", Band::Medium),
            ("b", Band::Medium),
            ("c", Band::Medium)
        ]
    );
    let item = key(&d, "a");
    run(
        &mut d,
        Op::Move {
            item,
            band: Band::Low,
            before: None,
        },
    );
    assert!(d.text().contains("## Low\n\n- [ ] a\n  a note under a\n"));
}

#[test]
fn stepping_walks_through_every_place_and_back() {
    let mut d = doc();
    let mut a = key(&d, "a");
    let mut seen = Vec::new();
    for _ in 0..6 {
        a = run(&mut d, Op::Step { item: a, up: false }).item.unwrap();
        let open = d.open();
        let at = open.iter().position(|i| i.text() == "a").unwrap();
        seen.push((at, open[at].band));
    }
    assert_eq!(
        seen,
        [
            (0, Band::Medium),
            (1, Band::Medium),
            (2, Band::Medium),
            (2, Band::Low),
            (3, Band::Low),
            (3, Band::Low),
        ]
    );
    for _ in 0..8 {
        a = run(&mut d, Op::Step { item: a, up: true }).item.unwrap();
    }
    assert_eq!(names(&d.open())[0], ("a", Band::High));
}

#[test]
fn removing_and_clearing_can_be_undone() {
    let mut d = doc();
    let b = key(&d, "b");
    let removed = run(&mut d, Op::Remove { item: b }).removed;
    assert!(!d.text().contains("- [ ] b"));
    run(&mut d, Op::Restore { removed });
    assert_eq!(d.text(), SAMPLE);

    let c = key(&d, "c");
    run(
        &mut d,
        Op::SetDone {
            item: c,
            done: true,
        },
    );
    let before = d.clone();
    let removed = run(&mut d, Op::ClearDone).removed;
    assert_eq!(removed.len(), 2);
    assert!(d.done().is_empty());
    run(&mut d, Op::Restore { removed });
    assert_eq!(names(&d.done()), names(&before.done()));
}

#[test]
fn equal_texts_are_told_apart() {
    let mut d = TodoDoc::parse("## Normal\n\n- [ ] x\n- [ ] y\n- [ ] x\n");
    let second = d.items()[2].key.clone();
    let first = d.items()[0].key.clone();
    run(
        &mut d,
        Op::Move {
            item: second,
            band: Band::Medium,
            before: Some(first),
        },
    );
    assert_eq!(d.text(), "## Normal\n\n- [ ] x\n- [ ] x\n- [ ] y\n");
}

#[test]
fn a_numbered_move_lands_on_that_number() {
    for (from, to) in [(1, 4), (4, 1), (2, 3), (3, 2), (1, 2), (2, 1), (3, 3)] {
        let mut d = doc();
        let name = d.open()[from - 1].text().to_owned();
        let band = d.open()[to - 1].band;
        let op = d.move_to_number(from, to).unwrap();
        run(&mut d, op);
        let open = d.open();
        assert_eq!(open[to - 1].text(), name, "{from} -> {to}");
        assert_eq!(open[to - 1].band, band, "{from} -> {to}");
    }
    assert!(doc().move_to_number(1, 9).is_err());
    assert!(doc().move_to_number(0, 1).is_err());
}

#[test]
fn normal_is_read_as_medium_and_never_rewritten() {
    assert_eq!(Band::from_name("Normal"), Some(Band::Medium));
    assert_eq!(Band::from_name(" medium "), Some(Band::Medium));
    assert_eq!(Band::from_name("LOW"), Some(Band::Low));
    assert_eq!(Band::from_name("done"), None);

    let text = "# Todo\n\n## High\n\n## Normal\n\n- [ ] one\n- [ ] two\n\n## Low\n\n## Done\n";
    let mut d = TodoDoc::parse(text);
    run(
        &mut d,
        Op::Add {
            text: "three".into(),
            band: Band::Medium,
        },
    );
    assert_eq!(
        d.text(),
        text.replace("- [ ] two\n", "- [ ] two\n- [ ] three\n")
    );
}

#[test]
fn both_headings_are_medium_in_file_order() {
    let d = TodoDoc::parse("## Medium\n\n- [ ] a\n\n## Normal\n\n- [ ] b\n\n## Low\n");
    assert_eq!(
        names(&d.items()),
        [("a", Band::Medium), ("b", Band::Medium),]
    );
    let mut d = d;
    run(
        &mut d,
        Op::Add {
            text: "c".into(),
            band: Band::Medium,
        },
    );
    assert!(
        d.text().contains("## Medium\n\n- [ ] a\n- [ ] c\n"),
        "{}",
        d.text()
    );
}

fn workspace(dir: &tempfile::TempDir) -> Workspace {
    Workspace::init(dir.path(), "KLN").unwrap()
}

/// At `let theirs = mine`: Another program rewrites the file with CRLF and a line of its own.
///
/// At `let gone = Op::Remove`: An edit of an item that is gone says so and writes nothing.
#[test]
fn a_change_keeps_line_endings_and_what_another_program_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let ws = workspace(&dir);
    assert_eq!(load(&ws).unwrap(), TodoDoc::default());
    let add = |text: &str| Op::Add {
        text: text.into(),
        band: Band::Medium,
    };
    let (mine, _) = change(&ws, &add("one")).unwrap();
    let theirs = mine
        .text()
        .replace("# Todo", "# Todo\n\nkeep me")
        .replace('\n', "\r\n");
    fs::write(path(&ws), theirs).unwrap();
    change(&ws, &add("two")).unwrap();
    let text = fs::read_to_string(path(&ws)).unwrap();
    assert!(text.contains("keep me\r\n"));
    assert!(text.contains("- [ ] one\r\n- [ ] two\r\n"));
    assert_eq!(text.matches('\n').count(), text.matches("\r\n").count());

    let gone = Op::Remove {
        item: ItemRef {
            text: "never".into(),
            done: false,
            nth: 0,
        },
    };
    assert!(change(&ws, &gone).is_err());
    assert_eq!(fs::read_to_string(path(&ws)).unwrap(), text);
}

const TWO_MEDIUM: &str = "# Todo\n\n## High\n\n## Medium\n\n- [ ] a\n\n## Normal\n\n- [ ] b\n\n## Low\n\n- [ ] c\n\n## Done\n";

#[test]
fn moves_go_to_the_last_medium_section_and_keep_headings() {
    let mut d = TodoDoc::parse(TWO_MEDIUM);
    let op = d.move_to_number(1, 2).unwrap();
    run(&mut d, op);
    assert_eq!(
        names(&d.open()),
        [("b", Band::Medium), ("a", Band::Medium), ("c", Band::Low)]
    );
    assert!(
        d.text().contains("## Normal\n\n- [ ] b\n- [ ] a\n"),
        "{}",
        d.text()
    );

    let mut d = TodoDoc::parse(TWO_MEDIUM);
    let item = key(&d, "c");
    run(
        &mut d,
        Op::Move {
            item,
            band: Band::Medium,
            before: None,
        },
    );
    assert_eq!(
        names(&d.open()),
        [
            ("a", Band::Medium),
            ("b", Band::Medium),
            ("c", Band::Medium)
        ]
    );
    assert!(
        d.text().contains("## Normal\n\n- [ ] b\n- [ ] c\n"),
        "{}",
        d.text()
    );
    assert!(
        d.text().contains("## Medium\n\n- [ ] a\n\n"),
        "{}",
        d.text()
    );
    assert_eq!(d.text().matches("## Medium").count(), 1);
    assert_eq!(d.text().matches("## Normal").count(), 1);
}

#[test]
fn unticking_goes_to_the_last_medium_section_and_keeps_headings() {
    let mut d = TodoDoc::parse(TWO_MEDIUM);
    let item = key(&d, "a");
    run(&mut d, Op::SetDone { item, done: true });
    let item = key(&d, "a");
    run(&mut d, Op::SetDone { item, done: false });
    assert!(
        d.text().contains("## Normal\n\n- [ ] b\n- [ ] a\n"),
        "{}",
        d.text()
    );
    assert_eq!(d.text().matches("## Medium").count(), 1);
    assert_eq!(d.text().matches("## Normal").count(), 1);
    assert_eq!(
        names(&d.open()),
        [("b", Band::Medium), ("a", Band::Medium), ("c", Band::Low)]
    );
}

#[test]
fn undo_puts_an_item_back_under_the_same_of_two_medium_headings() {
    for second in ["Normal", "Medium"] {
        let text = format!("## Medium\n\n- [ ] one\n\n## {second}\n\n- [ ] two\n");
        let mut d = TodoDoc::parse(&text);
        let item = key(&d, "two");
        let removed = run(&mut d, Op::Remove { item }).removed;
        run(&mut d, Op::Restore { removed });
        assert_eq!(d, TodoDoc::parse(&text), "{second}");
    }
}
