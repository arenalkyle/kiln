#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::{Env, ticket_text};
use kiln_core::index::{Index, ListQuery};
use kiln_core::ticket::renumber_duplicates;

const EARLY: &str = "2026-12-01T09:00:00Z";
const LATE: &str = "2026-12-02T09:00:00Z";

fn set_counter(env: &Env, n: u32) {
    fs::write(env.ws.counter_path(), format!("{n}\n")).unwrap();
}

fn names(env: &Env) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(env.ws.tickets_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// At `let strip = |s: &str|`: Apart from id, updated and the comment, the file is the original
/// text.
///
/// At `assert_eq!(index.list(&ListQuery::default()).unwra …`: The index now has two distinct
/// Tickets, and a second sync changes nothing.
#[test]
fn duplicate_pair_keeps_earliest_and_renumbers_the_other() {
    let env = Env::new();
    set_counter(&env, 6);
    let kept = ticket_text("kiln-5", "Not Started", EARLY, "x-keep: yes\n");
    env.write("kiln-5.md", &kept);
    let dup = ticket_text("kiln-5", "In Progress", LATE, "x-custom: {a: 1}\n");
    env.write("kiln-5 (conflict).md", &dup);

    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    let report = index.sync().unwrap();
    assert_eq!(report.renumbered.len(), 1);
    assert_eq!(report.renumbered[0].old.to_string(), "kiln-5");
    assert_eq!(report.renumbered[0].new.to_string(), "kiln-6");
    assert_eq!(names(&env), ["kiln-5.md", "kiln-6.md"]);
    assert_eq!(env.read("kiln-5.md"), kept, "kept ticket is untouched");
    assert_eq!(fs::read_to_string(env.ws.counter_path()).unwrap(), "7\n");

    let moved = env.read("kiln-6.md");
    assert!(moved.contains("id: kiln-6\n"));
    assert!(moved.contains("x-custom: {a: 1}\n"));
    assert!(moved.contains("state: In Progress\n"));
    assert!(moved.contains("## Comments\n"));
    assert!(moved.contains("kiln: renumbered from kiln-5 to kiln-6"));
    let strip = |s: &str| {
        s.lines()
            .filter(|l| !l.starts_with("id:") && !l.starts_with("updated:"))
            .filter(|l| !l.contains("renumbered") && *l != "## Comments")
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(strip(&moved).trim_end(), strip(&dup).trim_end());

    assert_eq!(index.list(&ListQuery::default()).unwrap().len(), 2);
    assert!(index.sync().unwrap().renumbered.is_empty());
}

#[test]
fn tie_on_created_keeps_the_smaller_file_name() {
    let env = Env::new();
    set_counter(&env, 3);
    env.write(
        "b.md",
        &ticket_text("kiln-1", "Not Started", EARLY, "x: b\n"),
    );
    env.write(
        "a.md",
        &ticket_text("kiln-1", "Not Started", EARLY, "x: a\n"),
    );
    let moved = renumber_duplicates(&env.ws).unwrap();
    assert_eq!(moved.len(), 1);
    assert!(env.read("a.md").contains("id: kiln-1\n"));
    assert!(env.read("kiln-3.md").contains("x: b"));
    assert!(!env.path("b.md").exists());
}

/// At `set_counter(&env, 1);`: counter is behind the files (e.g. after a git merge)
#[test]
fn renumbering_skips_ids_that_already_exist() {
    let env = Env::new();
    set_counter(&env, 1);
    env.write(
        "kiln-1.md",
        &ticket_text("kiln-1", "Not Started", EARLY, ""),
    );
    env.write(
        "kiln-2.md",
        &ticket_text("kiln-2", "Not Started", EARLY, ""),
    );
    env.write("dup.md", &ticket_text("kiln-1", "Not Started", LATE, ""));
    let moved = renumber_duplicates(&env.ws).unwrap();
    assert_eq!(moved[0].new.to_string(), "kiln-3");
}

/// At `let grand = |created: &str|`: Grandchild under the moved child, also duplicated.
#[test]
fn children_follow_the_renumbered_parent() {
    let env = Env::new();
    set_counter(&env, 20);
    let child = |created: &str, title: &str| {
        ticket_text("kiln-5.1", "Not Started", created, "")
            .replace("parent: null", "parent: kiln-5")
            .replace("Ticket kiln-5.1", title)
    };
    env.write(
        "kiln-5.md",
        &ticket_text("kiln-5", "Not Started", EARLY, ""),
    );
    env.write("kiln-5.1.md", &child(EARLY, "kept child"));
    env.write("p-copy.md", &ticket_text("kiln-5", "Not Started", LATE, ""));
    env.write("c-copy.md", &child(LATE, "moved child"));
    let grand = |created: &str| {
        ticket_text("kiln-5.1.1", "Not Started", created, "")
            .replace("parent: null", "parent: kiln-5.1")
    };
    env.write("kiln-5.1.1.md", &grand(EARLY));
    env.write("g-copy.md", &grand(LATE));

    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    let report = index.sync().unwrap();
    assert_eq!(report.renumbered.len(), 3);
    assert_eq!(
        names(&env),
        [
            "kiln-20.1.1.md",
            "kiln-20.1.md",
            "kiln-20.md",
            "kiln-5.1.1.md",
            "kiln-5.1.md",
            "kiln-5.md"
        ]
    );
    let moved_child = env.read("kiln-20.1.md");
    assert!(moved_child.contains("id: kiln-20.1\n"));
    assert!(moved_child.contains("parent: kiln-20\n"));
    assert!(moved_child.contains("moved child"));
    let moved_grand = env.read("kiln-20.1.1.md");
    assert!(moved_grand.contains("id: kiln-20.1.1\n"));
    assert!(moved_grand.contains("parent: kiln-20.1\n"));
    assert!(env.read("kiln-5.1.md").contains("kept child"));
    assert!(env.read("kiln-5.1.md").contains("parent: kiln-5\n"));

    let moved = index.resolve("kiln-20").unwrap();
    let kids = index.children(&moved.id).unwrap();
    assert_eq!(kids.len(), 1);
    assert_eq!(kids[0].id.to_string(), "kiln-20.1");
}

#[test]
fn duplicate_child_without_duplicate_parent_takes_the_next_child_number() {
    let env = Env::new();
    let child = |created: &str| {
        ticket_text("kiln-5.1", "Not Started", created, "")
            .replace("parent: null", "parent: kiln-5")
    };
    env.write(
        "kiln-5.md",
        &ticket_text("kiln-5", "Not Started", EARLY, ""),
    );
    env.write("kiln-5.1.md", &child(EARLY));
    env.write(
        "kiln-5.2.md",
        &ticket_text("kiln-5.2", "Not Started", EARLY, ""),
    );
    env.write("dup.md", &child(LATE));
    renumber_duplicates(&env.ws).unwrap();
    assert!(env.read("kiln-5.3.md").contains("parent: kiln-5\n"));
}

#[test]
fn references_and_unrelated_files_are_left_alone() {
    let env = Env::new();
    set_counter(&env, 10);
    env.write(
        "kiln-5.md",
        &ticket_text("kiln-5", "Not Started", EARLY, ""),
    );
    env.write("dup.md", &ticket_text("kiln-5", "Not Started", LATE, ""));
    let other = "---\r\nid: kiln-7\r\ntitle: Other\r\nstate: Not Started\r\nblocks: [kiln-5]\r\nparent: kiln-5\r\ndiscovered_from: [kiln-5]\r\nblockedBy: [kiln-5]\r\nx-keep: 'quoted'\r\ncreated: 2026-12-01T09:00:00Z\r\nupdated: 2026-12-01T09:00:00Z\r\n---\r\nlinks kiln-5\r\n";
    env.write("kiln-7.md", other);
    renumber_duplicates(&env.ws).unwrap();
    assert_eq!(env.read("kiln-7.md"), other);
    assert!(env.path("kiln-10.md").exists());
}

#[test]
fn no_duplicates_means_no_changes() {
    let env = Env::new();
    env.write(
        "kiln-1.md",
        &ticket_text("kiln-1", "Not Started", EARLY, ""),
    );
    assert!(renumber_duplicates(&env.ws).unwrap().is_empty());
}
