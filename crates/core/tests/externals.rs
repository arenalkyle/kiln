//! External ticket stubs: created when a Session binds, indexed, listed with their Sessions.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::Env;
use kiln_core::ExternalPrefix;
use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::index::Index;
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::ticket::ensure_external_stub;
use time::OffsetDateTime;

fn prefixes() -> Vec<ExternalPrefix> {
    vec![ExternalPrefix {
        prefix: "UX".into(),
        url_template: "https://linear.test/{id}".into(),
    }]
}

fn ts(sec: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + sec).unwrap()
}

fn log(env: &Env, id: &str) -> std::path::PathBuf {
    env.dirs.events_dir().join(format!("{id}.jsonl"))
}

fn start(env: &Env, id: &str, binding: Binding) {
    let ev = KilnEvent::SessionStarted {
        binding,
        workspace: workspace_key_of(&env.ws),
        cwd: env.ws.root().to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    append_line(&log(env, id), &kiln_line(id, ts(0), &ev)).unwrap();
}

fn prompt(env: &Env, id: &str, sec: i64, text: &str) {
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{{\"hook_event_name\":\"UserPromptSubmit\",\"prompt\":\"{text}\"}}}}\n",
        format_ts(ts(sec))
    );
    append_line(&log(env, id), &line).unwrap();
}

/// At `let mine = format!("{text}my notes\n");`: The user edits the stub; later events and other
/// Sessions never overwrite it.
#[test]
fn binding_a_session_creates_the_stub_once() {
    let env = Env::new();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    start(&env, "aaa", Binding::Scratch);
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    assert!(!env.ws.root().join("external").join("UX-12.md").exists());

    prompt(&env, "aaa", 1, "please fix UX-12 today");
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let stub = env.ws.root().join("external").join("UX-12.md");
    let text = fs::read_to_string(&stub).unwrap();
    assert!(text.contains("id: UX-12"), "{text}");
    assert!(text.contains("url: 'https://linear.test/UX-12'"), "{text}");

    let mine = format!("{text}my notes\n");
    fs::write(&stub, &mine).unwrap();
    prompt(&env, "aaa", 2, "more on UX-12");
    start(
        &env,
        "bbb",
        Binding::External {
            id: "UX-12".into(),
            url: "https://linear.test/UX-12".into(),
        },
    );
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    assert_eq!(fs::read_to_string(&stub).unwrap(), mine);
}

#[test]
fn a_session_started_on_an_external_ticket_gets_a_stub_and_the_index_lists_it() {
    let env = Env::new();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    let url = "https://linear.test/UX-7".to_string();
    start(
        &env,
        "aaa",
        Binding::External {
            id: "UX-7".into(),
            url,
        },
    );
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let externals = index.externals().unwrap();
    assert_eq!(externals.len(), 1);
    assert_eq!(externals[0].id, "UX-7");
    assert_eq!(externals[0].url, "https://linear.test/UX-7");
    assert_eq!(
        externals[0].path,
        env.ws.root().join("external").join("UX-7.md")
    );
    let sessions = index.sessions_for_external("ux-7").unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "aaa");
    assert!(index.sessions_for_external("UX-8").unwrap().is_empty());
}

/// At `fs::create_dir_all(env.ws.root().join("external"). …`: A folder named like an ID and a
/// non-markdown file are not stubs.
///
/// At `std::thread::sleep(std::time::Duration::from_milli …`: A second sync of unchanged files
/// reports nothing (outside the racy window).
#[test]
fn rebuild_and_edits_keep_the_externals_index_in_step() {
    let env = Env::new();
    ensure_external_stub(&env.ws, "UX-1", "https://linear.test/UX-1").unwrap();
    fs::write(
        env.ws.root().join("external").join("UX-2.md"),
        "---\nid: UX-2\ntitle: Second\ncreated: 2026-12-21T10:00:00Z\n---\nnotes\n",
    )
    .unwrap();
    fs::create_dir_all(env.ws.root().join("external").join("UX-3")).unwrap();
    fs::write(env.ws.root().join("external").join("README.txt"), "x").unwrap();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    let report = index.sync().unwrap();
    assert_eq!(report.externals, 2);
    let ids: Vec<_> = index
        .externals()
        .unwrap()
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, ["UX-1", "UX-2"]);
    assert_eq!(
        index.external("ux-2").unwrap().unwrap().title.as_deref(),
        Some("Second")
    );

    std::thread::sleep(std::time::Duration::from_millis(2100));
    assert_eq!(index.sync().unwrap().externals, 0);

    fs::remove_file(env.ws.root().join("external").join("UX-1.md")).unwrap();
    assert_eq!(index.sync().unwrap().externals, 1);
    assert_eq!(index.externals().unwrap().len(), 1);

    index.rebuild().unwrap();
    assert_eq!(index.externals().unwrap().len(), 1);
}

#[test]
fn a_version_3_index_is_upgraded_in_place() {
    let env = Env::new();
    {
        let mut index = Index::open(&env.ws, &env.dirs).unwrap();
        index.sync().unwrap();
    }
    let path = kiln_core::index::index_path(&env.ws, &env.dirs);
    {
        let conn = rusqlite_conn(&path);
        conn.execute_batch("DROP TABLE externals;").unwrap();
        conn.execute(
            "UPDATE meta SET value = '3' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    }
    ensure_external_stub(&env.ws, "UX-5", "").unwrap();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    assert_eq!(index.sync().unwrap().externals, 1);
    assert_eq!(index.externals().unwrap()[0].id, "UX-5");
}

fn rusqlite_conn(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).unwrap()
}
