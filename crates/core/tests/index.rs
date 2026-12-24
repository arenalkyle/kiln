#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::time::{Duration, Instant};

use common::{Env, ticket_text};
use kiln_core::index::{Index, IndexService, ListQuery, SCHEMA_VERSION, index_path};
use kiln_core::ticket::{State, Ticket, create_ticket, ready};

const T0: &str = "2026-12-01T09:00:00Z";

fn ids(v: &[kiln_core::index::IndexedTicket]) -> Vec<String> {
    v.iter().map(|t| t.id.to_string()).collect()
}

#[test]
fn rebuild_indexes_every_file_and_edges() {
    let env = Env::new();
    env.write(
        "kiln-1.md",
        &ticket_text("kiln-1", "Not Started", T0, "priority: high\n"),
    );
    env.write(
        "kiln-2.md",
        &ticket_text("kiln-2", "In Progress", T0, "")
            .replace("labels: []", "labels: [core, UI]")
            .replace("parent: null", "parent: kiln-1"),
    );
    env.write("notes.txt", "ignored");
    env.write("broken.md", "no frontmatter");
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    let report = index.rebuild().unwrap();
    assert_eq!(report.added, 2);
    assert_eq!(report.errors.len(), 1);
    let all = index.list(&ListQuery::default()).unwrap();
    assert_eq!(ids(&all), ["kiln-1", "kiln-2"]);
    assert_eq!(all[0].priority.map(|p| p.as_str()), Some("high"));
    assert_eq!(all[1].labels, ["core", "UI"]);
    assert_eq!(ids(&index.children(&all[0].id).unwrap()), ["kiln-2"]);
    let by_label = index
        .list(&ListQuery {
            label: Some("ui".into()),
            ..ListQuery::default()
        })
        .unwrap();
    assert_eq!(ids(&by_label), ["kiln-2"]);
    let by_state = index
        .list(&ListQuery {
            state: Some(State::NotStarted),
            ..ListQuery::default()
        })
        .unwrap();
    assert_eq!(ids(&by_state), ["kiln-1"]);
}

/// At `std::thread::sleep(Duration::from_millis(2100));`: Let the files age out of the
/// racy-timestamp window so unchanged files are skipped.
#[test]
fn incremental_sync_only_touches_changes_and_removals() {
    let env = Env::new();
    env.write("kiln-1.md", &ticket_text("kiln-1", "Not Started", T0, ""));
    env.write("kiln-2.md", &ticket_text("kiln-2", "Not Started", T0, ""));
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    assert_eq!(index.sync().unwrap().added, 2);

    std::thread::sleep(Duration::from_millis(2100));
    let report = index.sync().unwrap();
    assert!(!report.changed(), "{report:?}");

    env.write(
        "kiln-2.md",
        &ticket_text("kiln-2", "Done", T0, "closed: 2026-12-02T00:00:00Z\n"),
    );
    env.write("kiln-3.md", &ticket_text("kiln-3", "Not Started", T0, ""));
    let report = index.sync().unwrap();
    assert_eq!((report.added, report.updated, report.removed), (1, 1, 0));
    assert_eq!(index.resolve("kiln-2").unwrap().state, State::Done);

    fs::remove_file(env.path("kiln-1.md")).unwrap();
    let report = index.sync().unwrap();
    assert_eq!(report.removed, 1);
    assert_eq!(
        ids(&index.list(&ListQuery::default()).unwrap()),
        ["kiln-2", "kiln-3"]
    );
}

/// At `let text`: "In Progress" vs "Not Started" differ in length; use a same-length title swap
/// instead.
#[test]
fn same_size_rewrite_is_noticed() {
    let env = Env::new();
    env.write("kiln-1.md", &ticket_text("kiln-1", "Not Started", T0, ""));
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    let text =
        ticket_text("kiln-1", "Not Started", T0, "").replace("Ticket kiln-1", "Ticket kiln-X");
    env.write("kiln-1.md", &text);
    index.sync().unwrap();
    assert_eq!(index.resolve("kiln-1").unwrap().title, "Ticket kiln-X");
}

#[test]
fn schema_mismatch_and_corruption_trigger_a_rebuild() {
    let env = Env::new();
    env.write("kiln-1.md", &ticket_text("kiln-1", "Not Started", T0, ""));
    let db = index_path(&env.ws, &env.dirs);
    {
        let mut index = Index::open(&env.ws, &env.dirs).unwrap();
        index.sync().unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "UPDATE meta SET value = ?1 WHERE key = 'schema_version'",
            [(SCHEMA_VERSION + 1).to_string()],
        )
        .unwrap();
        conn.execute("DELETE FROM tickets", []).unwrap();
    }
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    assert!(index.list(&ListQuery::default()).unwrap().is_empty());
    assert_eq!(index.sync().unwrap().added, 1);
    drop(index);

    fs::write(
        &db,
        b"this is not a sqlite database at all, just garbage bytes",
    )
    .unwrap();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    assert_eq!(index.sync().unwrap().added, 1);
    assert_eq!(index.resolve("kiln-1").unwrap().title, "Ticket kiln-1");
}

#[test]
fn find_matches_prefix_case_insensitively() {
    let env = Env::new();
    for id in ["kiln-1", "kiln-10", "kiln-2"] {
        env.write(&format!("{id}.md"), &ticket_text(id, "Not Started", T0, ""));
    }
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    assert_eq!(index.resolve("KILN-1").unwrap().id.to_string(), "kiln-1");
    assert_eq!(index.resolve("kiln-2").unwrap().id.to_string(), "kiln-2");
    assert!(matches!(
        index.resolve("kiln-"),
        Err(kiln_core::Error::AmbiguousTicketId { .. })
    ));
    assert!(matches!(
        index.resolve("kiln-9"),
        Err(kiln_core::Error::TicketNotFound(_))
    ));
    assert_eq!(index.resolve("kiln-10").unwrap().id.to_string(), "kiln-10");
}

#[test]
fn done_retention_hides_old_done_without_deleting() {
    let env = Env::new();
    env.write(
        "kiln-1.md",
        &ticket_text("kiln-1", "Done", T0, "closed: 2026-10-01T10:00:00Z\n"),
    );
    env.write(
        "kiln-2.md",
        &ticket_text("kiln-2", "Done", T0, "closed: 2026-12-20T10:00:00Z\n"),
    );
    env.write("kiln-3.md", &ticket_text("kiln-3", "Done", T0, ""));
    env.write("kiln-4.md", &ticket_text("kiln-4", "Not Started", T0, ""));
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    let now = time::macros::datetime!(2026-12-21 12:00 UTC);
    let q = |days| ListQuery {
        done_within_days: days,
        now: Some(now),
        ..ListQuery::default()
    };
    assert_eq!(
        ids(&index.list(&q(Some(30))).unwrap()),
        ["kiln-2", "kiln-3", "kiln-4"]
    );
    assert_eq!(ids(&index.list(&q(Some(1))).unwrap()), ["kiln-4"]);
    assert_eq!(
        ids(&index.list(&q(None)).unwrap()),
        ["kiln-1", "kiln-2", "kiln-3", "kiln-4"]
    );
    assert!(index.resolve("kiln-1").is_ok());
    assert!(env.path("kiln-1.md").exists());
}

/// At `let mut seed = 12345u64;`: Deterministic pseudo-random set mixing states, blocks and legacy
/// blockedBy.
fn generated(n: usize) -> Vec<(String, String)> {
    let mut seed = 12345u64;
    let mut next = move |m: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        usize::try_from(seed >> 33).unwrap() % m
    };
    (1..=n)
        .map(|i| {
            let state = ["Not Started", "In Progress", "Done"][next(3)];
            let mut blocks = Vec::new();
            for _ in 0..next(3) {
                blocks.push(format!("kiln-{}", 1 + next(n + 5)));
            }
            let extra = if next(5) == 0 {
                format!(
                    "blockedBy: [kiln-{}]
",
                    1 + next(n)
                )
            } else {
                String::new()
            };
            let text = ticket_text(&format!("kiln-{i}"), state, T0, &extra)
                .replace("blocks: []", &format!("blocks: [{}]", blocks.join(", ")));
            (format!("kiln-{i}.md"), text)
        })
        .collect()
}

#[test]
fn index_ready_agrees_with_core_ready() {
    let env = Env::new();
    for (name, text) in generated(300) {
        env.write(&name, &text);
    }
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    let tickets: Vec<Ticket> = fs::read_dir(env.ws.tickets_dir())
        .unwrap()
        .map(|e| Ticket::read(&e.unwrap().path()).unwrap())
        .collect();
    let expected: BTreeSet<String> = ready(&tickets).iter().map(|t| t.id.to_string()).collect();
    let got: BTreeSet<String> = ids(&index.ready().unwrap()).into_iter().collect();
    assert!(!expected.is_empty() && expected.len() < tickets.len());
    assert_eq!(got, expected);
}

#[test]
fn blockers_and_blocked_follow_edges_including_legacy() {
    let env = Env::new();
    env.write(
        "kiln-1.md",
        &ticket_text("kiln-1", "Not Started", T0, "").replace("blocks: []", "blocks: [kiln-2]"),
    );
    env.write("kiln-2.md", &ticket_text("kiln-2", "Not Started", T0, ""));
    env.write(
        "kiln-3.md",
        &ticket_text("kiln-3", "Not Started", T0, "blockedBy: [kiln-2]\n"),
    );
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    let k2 = index.resolve("kiln-2").unwrap().id;
    assert_eq!(ids(&index.blockers(&k2).unwrap()), ["kiln-1"]);
    assert_eq!(ids(&index.blocked_by(&k2).unwrap()), ["kiln-3"]);
    assert_eq!(ids(&index.ready().unwrap()), ["kiln-1"]);
    let mut edges: Vec<String> = index
        .blocking_edges()
        .unwrap()
        .iter()
        .map(|(a, b)| format!("{a}>{b}"))
        .collect();
    edges.sort();
    assert_eq!(edges, ["kiln-1>kiln-2", "kiln-2>kiln-3"]);
}

fn wait_for(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if check() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn watcher_updates_the_index_after_file_changes() {
    let env = Env::new();
    let index = Index::open(&env.ws, &env.dirs).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let service = IndexService::start(index, move |r| {
        let _ = tx.send(r.added + r.updated + r.removed);
    })
    .unwrap();
    assert!(
        service
            .index()
            .list(&ListQuery::default())
            .unwrap()
            .is_empty()
    );

    env.write("kiln-1.md", &ticket_text("kiln-1", "Not Started", T0, ""));
    wait_for("added ticket", || service.index().resolve("kiln-1").is_ok());
    assert!(rx.recv_timeout(Duration::from_secs(30)).is_ok());

    env.write("kiln-1.md", &ticket_text("kiln-1", "Done", T0, ""));
    wait_for("state change", || {
        service
            .index()
            .resolve("kiln-1")
            .is_ok_and(|t| t.state == State::Done)
    });

    fs::remove_file(env.path("kiln-1.md")).unwrap();
    wait_for("removal", || service.index().resolve("kiln-1").is_err());

    let created = create_ticket(&env.ws, "Made by API", None).unwrap();
    wait_for("created ticket", || {
        service.index().resolve(&created.id.to_string()).is_ok()
    });
}

/// The app opens the index from several threads at once, and the CLI beside it. Creating it must
/// not delete or recreate files another connection has open: on macOS and Linux that truncates the
/// mapped `-shm` file and kills the process with SIGBUS.
#[test]
fn many_threads_can_create_and_use_a_new_index_at_once() {
    for _ in 0..40 {
        let env = Env::new();
        env.write("kiln-1.md", &ticket_text("kiln-1", "Not Started", T0, ""));
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
                    index.sync().unwrap();
                    assert_eq!(index.resolve("kiln-1").unwrap().title, "Ticket kiln-1");
                });
            }
        });
    }
}

/// A rebuild (here: another schema version, as from an older or newer Kiln) happens in place, so
/// connections that are already open keep working on the same database.
///
/// At `env.write("kiln-2.md", &ticket_text("kiln-2", …`: The first connection sees what the second
/// one wrote.
#[test]
fn a_rebuild_under_an_open_connection_keeps_the_same_database() {
    let env = Env::new();
    env.write("kiln-1.md", &ticket_text("kiln-1", "Not Started", T0, ""));
    let mut first = Index::open(&env.ws, &env.dirs).unwrap();
    first.sync().unwrap();
    rusqlite::Connection::open(index_path(&env.ws, &env.dirs))
        .unwrap()
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'schema_version'",
            [(SCHEMA_VERSION + 1).to_string()],
        )
        .unwrap();

    let mut second = Index::open(&env.ws, &env.dirs).unwrap();
    assert!(second.list(&ListQuery::default()).unwrap().is_empty());
    assert_eq!(second.sync().unwrap().added, 1);
    env.write("kiln-2.md", &ticket_text("kiln-2", "Not Started", T0, ""));
    assert_eq!(second.sync().unwrap().added, 1);
    assert_eq!(first.resolve("kiln-2").unwrap().title, "Ticket kiln-2");
}
