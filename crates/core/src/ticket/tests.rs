//! Ticket file behaviour: round-trip fixtures, minimal edits, comments, legacy files.

use std::path::Path;

use time::macros::datetime;

use super::*;

const P: &str = "t.md";

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

fn parse(text: &str) -> Ticket {
    Ticket::parse(text, Path::new(P)).unwrap()
}

const LF: &str = r#"---
id: kiln-1
title: First ticket
state: Not Started
priority: high
labels: [ui, core]
blocks: []
parent: null
discovered_from: []
created: 2026-12-01T09:00:00Z
updated: 2026-12-01T09:00:00Z
---

# Body

Some text.
"#;

const UNKNOWN_KEYS: &str = r#"---
id: kiln-2
# a yaml comment
title: "Quoted: title"
state: In Progress   # trailing comment
x-custom: {a: 1}
labels:
  - alpha
  - 'beta'
blocks: [kiln-1]
parent: kiln-1
discovered_from:
- kiln-3
created: 2026-12-01T09:00:00+02:00
updated: 2026-12-02T10:00:00Z
---
Body with a `---` line below:

---

more
"#;

const CRLF_COMMENTS_NO_EOL: &str = "---\r\nid: kiln-3\r\ntitle: CRLF\r\nstate: Done\r\ncreated: 2026-12-01T09:00:00Z\r\nupdated: 2026-12-03T00:00:00Z\r\nclosed: 2026-12-03T00:00:00Z\r\nclose_reason: shipped\r\n---\r\n## Comments\r\n- 2026-12-02T10:00:00Z kyle: first\r\n- 2026-12-02T11:00:00Z bot: second";

const EMPTY_BODY: &str = "---\nid: kiln-4\ntitle: Empty\nstate: Not Started\ncreated: 2026-12-01T09:00:00Z\nupdated: 2026-12-01T09:00:00Z\n---\n";

const LEGACY: &str = "---\nid: TIX-7\ntitle: Legacy\nstatus: In Review\ntags: [ui]\nblockedBy: [TIX-3]\ncreated: 2025-01-01T00:00:00Z\nupdated: 2025-01-02T00:00:00Z\n---\nOld body.\n";

#[test]
fn fixtures_round_trip_byte_for_byte() {
    let fixtures = [
        LF.to_owned(),
        UNKNOWN_KEYS.to_owned(),
        crlf(LF),
        crlf(UNKNOWN_KEYS),
        CRLF_COMMENTS_NO_EOL.to_owned(),
        EMPTY_BODY.to_owned(),
        LEGACY.to_owned(),
        LF.trim_end().to_owned(),
        "---\nid: kiln-5\ntitle: '  spaced  '\nstate: Done\ncreated: 2026-12-01T09:00:00Z\nupdated: 2026-12-01T09:00:00Z\n---".to_owned(),
    ];
    for text in fixtures {
        let ticket = Ticket::parse(&text, Path::new(P)).unwrap();
        assert_eq!(ticket.render().unwrap(), text);
    }
}

#[test]
fn parses_typed_fields() {
    let t = parse(UNKNOWN_KEYS);
    assert_eq!(t.id.to_string(), "kiln-2");
    assert_eq!(t.title, "Quoted: title");
    assert_eq!(t.state, State::InProgress);
    assert_eq!(t.labels, ["alpha", "beta"]);
    assert_eq!(t.blocks[0].to_string(), "kiln-1");
    assert_eq!(
        t.parent.as_ref().map(ToString::to_string).as_deref(),
        Some("kiln-1")
    );
    assert_eq!(t.discovered_from[0].to_string(), "kiln-3");
    assert_eq!(t.created, datetime!(2026-12-01 07:00:00 UTC));
}

#[test]
fn changing_one_field_changes_only_its_line() {
    let mut t = parse(LF);
    t.title = "Changed".to_owned();
    let expected = LF.replacen("title: First ticket\n", "title: Changed\n", 1);
    assert_eq!(t.render().unwrap(), expected);

    let mut t = parse(&crlf(UNKNOWN_KEYS));
    t.state = State::Done;
    let expected = crlf(UNKNOWN_KEYS).replacen(
        "state: In Progress   # trailing comment\r\n",
        "state: Done\r\n",
        1,
    );
    assert_eq!(t.render().unwrap(), expected);
}

#[test]
fn clearing_optional_key_removes_only_that_key() {
    let mut t = parse(LF);
    t.priority = None;
    let expected = LF.replacen("priority: high\n", "", 1);
    assert_eq!(t.render().unwrap(), expected);
}

#[test]
fn list_replacement_collapses_only_the_list_entry() {
    let mut t = parse(UNKNOWN_KEYS);
    t.labels = vec!["x".to_owned()];
    let expected = UNKNOWN_KEYS.replacen("labels:\n  - alpha\n  - 'beta'\n", "labels: [x]\n", 1);
    assert_eq!(t.render().unwrap(), expected);
}

#[test]
fn save_writes_file_and_resets_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kiln-1.md");
    let mut t = parse(LF);
    t.title = "Saved".to_owned();
    t.save(&path).unwrap();
    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(on_disk, LF.replacen("First ticket", "Saved", 1));
    assert_eq!(Ticket::read(&path).unwrap().render().unwrap(), on_disk);
    assert_eq!(t.render().unwrap(), on_disk);
}

#[test]
fn add_comment_creates_section_at_end_of_body() {
    let mut t = parse(EMPTY_BODY);
    t.add_comment(datetime!(2026-12-02 10:00:00 UTC), "kyle", "hi there")
        .unwrap();
    let expected = EMPTY_BODY.to_owned() + "## Comments\n- 2026-12-02T10:00:00Z kyle: hi there\n";
    assert_eq!(t.render().unwrap(), expected);
    assert_eq!(t.comments.len(), 1);
}

#[test]
fn add_comment_appends_after_last_comment_in_crlf_file_without_eol() {
    let mut t = parse(CRLF_COMMENTS_NO_EOL);
    assert_eq!(t.comments.len(), 2);
    assert_eq!(t.comments[1].author, "bot");
    t.add_comment(datetime!(2026-12-02 12:00:00 UTC), "carol", "third")
        .unwrap();
    let expected = CRLF_COMMENTS_NO_EOL.to_owned() + "\r\n- 2026-12-02T12:00:00Z carol: third\r\n";
    assert_eq!(t.render().unwrap(), expected);
    assert_eq!(parse(&t.render().unwrap()).comments.len(), 3);
}

#[test]
fn add_comment_keeps_body_text_before_and_after_section() {
    let text = "---\nid: kiln-6\ntitle: T\nstate: Not Started\ncreated: 2026-12-01T09:00:00Z\nupdated: 2026-12-01T09:00:00Z\n---\nIntro\n\n## Comments\n- 2026-12-01T10:00:00Z a: one\n\n## Notes\nKeep me.\n";
    let mut t = parse(text);
    t.add_comment(datetime!(2026-12-01 11:00:00 UTC), "b", "two")
        .unwrap();
    let expected = text.replacen(
        "- 2026-12-01T10:00:00Z a: one\n",
        "- 2026-12-01T10:00:00Z a: one\n- 2026-12-01T11:00:00Z b: two\n",
        1,
    );
    assert_eq!(t.render().unwrap(), expected);
}

#[test]
fn add_comment_rejects_multiline_and_bad_author() {
    let mut t = parse(EMPTY_BODY);
    let at = datetime!(2026-12-02 10:00:00 UTC);
    assert!(t.add_comment(at, "kyle", "two\nlines").is_err());
    assert!(t.add_comment(at, "a:b", "x").is_err());
    assert!(t.add_comment(at, "", "x").is_err());
}

#[test]
fn new_ticket_renders_canonical_file() {
    let mut t = Ticket::new(TicketId::parse("kiln-1").unwrap(), "First");
    t.created = datetime!(2026-12-01 09:00:00 UTC);
    t.updated = t.created;
    t.priority = Some(Priority::High);
    let expected = "---\nid: kiln-1\ntitle: First\nstate: Not Started\npriority: high\nlabels: []\nblocks: []\nparent: null\ndiscovered_from: []\ncreated: 2026-12-01T09:00:00Z\nupdated: 2026-12-01T09:00:00Z\n---\n";
    assert_eq!(t.render().unwrap(), expected);
    let back = parse(expected);
    assert_eq!(back.priority, Some(Priority::High));
    assert_eq!(back.render().unwrap(), expected);
}

#[test]
fn new_ticket_quotes_titles_and_round_trips() {
    let mut t = Ticket::new(TicketId::parse("kiln-1").unwrap(), "Don't: ship");
    t.created = datetime!(2026-12-01 09:00:00 UTC);
    t.updated = t.created;
    let text = t.render().unwrap();
    assert!(text.contains("title: 'Don''t: ship'\n"));
    assert_eq!(parse(&text).title, "Don't: ship");
}

#[test]
fn multiline_title_is_an_error() {
    let t = Ticket::new(TicketId::parse("kiln-1").unwrap(), "a\nb");
    assert!(t.render().is_err());
}

#[test]
fn legacy_status_and_tags_map_on_read() {
    let t = parse(LEGACY);
    assert_eq!(t.state, State::InProgress);
    assert_eq!(t.labels, ["ui"]);
    assert_eq!(t.legacy_blocked_by[0].to_string(), "TIX-3");
}

#[test]
fn legacy_state_mapping_table() {
    let cases = [
        ("done", State::Done),
        ("Completed", State::Done),
        (" complete ", State::Done),
        ("closed", State::Done),
        ("canceled", State::Done),
        ("Cancelled", State::Done),
        ("in progress", State::InProgress),
        ("started", State::InProgress),
        ("In Review", State::InProgress),
        ("review", State::InProgress),
        ("doing", State::InProgress),
        ("active", State::InProgress),
        ("backlog", State::NotStarted),
        ("todo", State::NotStarted),
        ("triage", State::NotStarted),
        ("unstarted", State::NotStarted),
        ("", State::NotStarted),
    ];
    for (status, expected) in cases {
        assert_eq!(legacy_state(status), expected, "status {status:?}");
    }
}

#[test]
fn explicit_state_wins_over_status() {
    let text = "---\nid: kiln-1\ntitle: T\nstate: Done\nstatus: backlog\ncreated: 2026-12-01T09:00:00Z\nupdated: 2026-12-01T09:00:00Z\n---\n";
    assert_eq!(parse(text).state, State::Done);
}

#[test]
fn legacy_file_updated_keeps_status_and_tags() {
    let mut t = parse(LEGACY);
    t.labels = vec!["ui".to_owned(), "core".to_owned()];
    let expected = LEGACY.replacen(
        "updated: 2025-01-02T00:00:00Z\n",
        "updated: 2025-01-02T00:00:00Z\nlabels: [ui, core]\n",
        1,
    );
    assert_eq!(t.render().unwrap(), expected);

    t.state = State::Done;
    let expected = expected.replacen(
        "labels: [ui, core]\n",
        "state: Done\nlabels: [ui, core]\n",
        1,
    );
    assert_eq!(t.render().unwrap(), expected);
    assert!(expected.contains("status: In Review\n") && expected.contains("tags: [ui]\n"));
}

#[test]
fn legacy_file_unmodified_gains_no_keys() {
    let t = parse(LEGACY);
    assert_eq!(t.render().unwrap(), LEGACY);
}

#[test]
fn invalid_state_value_is_an_error() {
    let text = "---\nid: kiln-1\ntitle: T\nstate: Blocked\ncreated: 2026-12-01T09:00:00Z\nupdated: 2026-12-01T09:00:00Z\n---\n";
    assert!(Ticket::parse(text, Path::new(P)).is_err());
}

#[test]
fn missing_frontmatter_is_an_error() {
    assert!(Ticket::parse("no frontmatter\n", Path::new(P)).is_err());
}

const NO_ID: &str = "---\ntitle: Legacy no id\nstatus: Done\ncreated: 2025-01-01T00:00:00Z\nupdated: 2025-01-02T00:00:00Z\n---\n";

#[test]
fn missing_id_falls_back_to_file_stem_and_is_not_written() {
    let t = Ticket::parse(NO_ID, Path::new("kiln-9.md")).unwrap();
    assert_eq!(t.id.to_string(), "kiln-9");
    assert_eq!(t.state, State::Done);
    assert_eq!(t.render().unwrap(), NO_ID);
}

#[test]
fn missing_id_with_invalid_stem_is_an_error() {
    let err = Ticket::parse(NO_ID, Path::new("notes.md")).unwrap_err();
    assert!(err.to_string().contains("`id`"));
}

#[test]
fn changing_fallback_id_writes_an_id_key() {
    let mut t = Ticket::parse(NO_ID, Path::new("kiln-9.md")).unwrap();
    t.id = TicketId::parse("kiln-10").unwrap();
    assert_eq!(
        t.render().unwrap(),
        NO_ID.replacen(
            "updated: 2025-01-02T00:00:00Z
",
            "updated: 2025-01-02T00:00:00Z
id: kiln-10
",
            1
        )
    );
}

#[test]
fn create_ticket_allocates_top_level_ids_and_writes_files() {
    use crate::workspace::Workspace;
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::init(dir.path().join("ws"), "kiln").unwrap();
    let a = create_ticket(&ws, "A", None).unwrap();
    let b = create_ticket(&ws, "B", None).unwrap();
    assert_eq!(a.id.to_string(), "kiln-1");
    assert_eq!(b.id.to_string(), "kiln-2");
    assert_eq!(
        std::fs::read_to_string(ws.counter_path()).unwrap().trim(),
        "3"
    );
    let back = Ticket::read(&ws.tickets_dir().join("kiln-2.md")).unwrap();
    assert_eq!(back.title, "B");
    assert_eq!(back.render().unwrap(), b.render().unwrap());
}

#[test]
fn create_new_refuses_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.md");
    create_new(&path, b"first").unwrap();
    assert!(create_new(&path, b"second").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");
}

#[test]
fn create_ticket_child_follows_existing_files() {
    use crate::workspace::Workspace;
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::init(dir.path().join("ws"), "kiln").unwrap();
    for name in [
        "kiln-1.md",
        "kiln-1.2.md",
        "kiln-1.10.md",
        "kiln-1.2.1.md",
        "kiln-2.5.md",
        "notes.md",
    ] {
        std::fs::write(ws.tickets_dir().join(name), "").unwrap();
    }
    let parent = TicketId::parse("kiln-1").unwrap();
    assert_eq!(
        create_ticket(&ws, "c", Some(&parent))
            .unwrap()
            .id
            .to_string(),
        "kiln-1.11"
    );
    let nested = TicketId::parse("kiln-1.2").unwrap();
    assert_eq!(
        create_ticket(&ws, "n", Some(&nested))
            .unwrap()
            .id
            .to_string(),
        "kiln-1.2.2"
    );
    let empty = TicketId::parse("kiln-3").unwrap();
    assert_eq!(
        create_ticket(&ws, "e", Some(&empty))
            .unwrap()
            .id
            .to_string(),
        "kiln-3.1"
    );
}

#[test]
fn concurrent_child_creation_yields_unique_ids_and_files() {
    use crate::workspace::Workspace;
    use std::collections::HashSet;
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::init(dir.path().join("ws"), "kiln").unwrap();
    let parent = TicketId::parse("kiln-1").unwrap();
    let ids: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..8)
            .map(|_| {
                s.spawn(|| {
                    (0..5)
                        .map(|_| {
                            create_ticket(&ws, "child", Some(&parent))
                                .unwrap()
                                .id
                                .to_string()
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    let unique: HashSet<&String> = ids.iter().collect();
    assert_eq!(ids.len(), 40);
    assert_eq!(unique.len(), 40);
    for id in &ids {
        assert!(
            ws.tickets_dir().join(format!("{id}.md")).is_file(),
            "{id} missing"
        );
    }
}

/// At `let plain = text.replace("working_doc: 'https:`: Setting it on a file without the key
/// appends one line at the end of the frontmatter.
#[test]
fn working_doc_key_round_trips_and_is_written_through_the_field_path() {
    let text = "---\nid: kiln-1\ntitle: T\nstate: Not Started\nlabels: []\nblocks: []\nparent: null\ndiscovered_from: []\ncreated: 2026-12-21T10:00:00Z\nupdated: 2026-12-21T10:00:00Z\nworking_doc: 'https://docs.test/x'\nowner: kyle\n---\nBody\n";
    let path = Path::new("kiln-1.md");
    let mut t = Ticket::parse(text, path).unwrap();
    assert_eq!(t.working_doc.as_deref(), Some("https://docs.test/x"));
    assert_eq!(
        t.render().unwrap(),
        text,
        "untouched file is byte-identical"
    );
    t.working_doc = Some("notes/spec.md".into());
    assert_eq!(
        t.render().unwrap(),
        text.replace("'https://docs.test/x'", "notes/spec.md")
    );
    t.working_doc = None;
    assert_eq!(
        t.render().unwrap(),
        text.replace("working_doc: 'https://docs.test/x'\n", "")
    );
    let plain = text.replace("working_doc: 'https://docs.test/x'\n", "");
    let mut p = Ticket::parse(&plain, path).unwrap();
    assert_eq!(p.working_doc, None);
    p.working_doc = Some("https://a.test".into());
    assert_eq!(
        p.render().unwrap(),
        plain.replace(
            "owner: kyle\n",
            "owner: kyle\nworking_doc: 'https://a.test'\n"
        )
    );
}

#[test]
fn repo_round_trips_and_leaves_the_rest_of_the_file_alone() {
    let text = "---\r\nid: kiln-1\r\ntitle: 'T'  # kept\r\nstate: Not Started\r\nfuture: {a: 1}\r\n\
                repo:   \"app\"   # why\r\ncreated: 2026-01-01T00:00:00Z\r\n\
                updated: 2026-01-01T00:00:00Z\r\n---\r\nbody  \r\n";
    let path = Path::new("kiln-1.md");
    let mut t = Ticket::parse(text, path).unwrap();
    assert_eq!(t.repo.as_deref(), Some("app"));
    assert_eq!(t.render().unwrap(), text);
    t.title = "U".into();
    assert!(t.render().unwrap().contains("repo:   \"app\"   # why\r\n"));

    let windows = r"C:\some folder\repo: #1";
    t.repo = Some(windows.into());
    let out = t.render().unwrap();
    assert!(out.contains("future: {a: 1}\r\n") && out.ends_with("body  \r\n"));
    assert_eq!(
        Ticket::parse(&out, path).unwrap().repo.as_deref(),
        Some(windows)
    );
    t.repo = None;
    assert!(!t.render().unwrap().contains("repo:"));

    let odd = text.replace("\"app\"   # why", "[a, b]");
    let mut t = Ticket::parse(&odd, path).unwrap();
    assert_eq!(t.repo, None);
    t.title = "U".into();
    assert!(t.render().unwrap().contains("repo:   [a, b]\r\n"));
}
