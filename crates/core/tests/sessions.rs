//! Sessions in the index: derived from spool files, incremental, rebuildable.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::Env;
use kiln_core::accounts::First;
use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::index::Index;
use kiln_core::session::{
    Binding, SessionState, StartOptions, prepare_session_opts, workspace_key_of,
};
use kiln_core::{ExternalPrefix, Settings};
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

fn kiln(env: &Env, id: &str, sec: i64, event: &KilnEvent) {
    append_line(&log(env, id), &kiln_line(id, ts(sec), event)).unwrap();
}

fn hook(env: &Env, id: &str, sec: i64, payload: &str) {
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
        format_ts(ts(sec))
    );
    append_line(&log(env, id), &line).unwrap();
}

fn start(env: &Env, id: &str, binding: Binding, branch: Option<&str>) {
    kiln(
        env,
        id,
        0,
        &KilnEvent::SessionStarted {
            binding,
            workspace: workspace_key_of(&env.ws),
            cwd: env.ws.root().to_string_lossy().into_owned(),
            agent: "claude".into(),
            branch: branch.map(str::to_owned),
            pid: None,
            resumed_from: None,
        },
    );
}

#[test]
fn sessions_follow_the_log_incrementally() {
    let env = Env::new();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    assert!(index.sync_sessions(&env.dirs, &prefixes()).unwrap().updated == 0);

    start(&env, "aaa", Binding::Scratch, None);
    let r = index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    assert_eq!(r.updated, 1);
    let s = index.session("aaa").unwrap();
    assert_eq!(s.state, SessionState::Starting);

    kiln(&env, "aaa", 1, &KilnEvent::TerminalAttached { terminal: 2 });
    hook(
        &env,
        "aaa",
        2,
        r#"{"hook_event_name":"SessionStart","session_id":"c1"}"#,
    );
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let s = index.session("aaa").unwrap();
    assert_eq!(
        (s.state, s.terminal, s.events),
        (SessionState::Running, Some(2), 1)
    );

    assert!(
        !index
            .sync_sessions(&env.dirs, &prefixes())
            .unwrap()
            .changed()
    );

    hook(
        &env,
        "aaa",
        3,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"fix UX-12"}"#,
    );
    hook(
        &env,
        "aaa",
        4,
        r#"{"hook_event_name":"SessionEnd","reason":"other"}"#,
    );
    kiln(&env, "aaa", 5, &KilnEvent::TerminalExited { code: Some(0) });
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let s = index.session("aa").unwrap();
    assert_eq!(s.state, SessionState::Ended);
    assert_eq!(s.exit_code, Some(0));
    assert_eq!(s.binding.id(), Some("UX-12"));
    assert_eq!(s.events, 3);
    assert_eq!(s.agent_session.as_deref(), Some("c1"));
}

/// At `append_line(&log(&env, "b2"), …`: A garbage line is counted, not fatal.
///
/// At `drop(index);`: Deleting the database loses nothing either.
#[test]
fn rebuild_from_logs_gives_the_same_sessions() {
    let env = Env::new();
    start(&env, "b1", Binding::Ticket("kiln-1".into()), None);
    hook(
        &env,
        "b1",
        1,
        r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{}}"#,
    );
    start(&env, "b2", Binding::Scratch, Some("ux-5-thing"));
    hook(
        &env,
        "b2",
        1,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#,
    );
    append_line(&log(&env, "b2"), "garbage\n").unwrap();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let before = index.sessions().unwrap();
    assert_eq!(before.len(), 2);
    assert_eq!(before[0].id, "b2");
    assert_eq!(before[0].binding.id(), Some("UX-5"));
    assert_eq!(before[0].skipped_lines, 1);

    index.rebuild_sessions(&env.dirs, &prefixes()).unwrap();
    assert_eq!(index.sessions().unwrap(), before);

    drop(index);
    for entry in fs::read_dir(env.dirs.data_dir().join("index")).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let mut fresh = Index::open(&env.ws, &env.dirs).unwrap();
    assert!(fresh.sessions().unwrap().is_empty());
    fresh.sync_sessions(&env.dirs, &prefixes()).unwrap();
    assert_eq!(fresh.sessions().unwrap(), before);
}

/// At `hook(&env, "c2", 0, …`: No started line first: not ours either.
#[test]
fn other_workspaces_and_foreign_logs_are_ignored() {
    let env = Env::new();
    let other = tempfile::tempdir().unwrap();
    let other_ws = kiln_core::Workspace::init(other.path().join("ws"), "oth").unwrap();
    kiln(
        &env,
        "c1",
        0,
        &KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: workspace_key_of(&other_ws),
            cwd: "/x".into(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        },
    );
    hook(&env, "c2", 0, r#"{"hook_event_name":"Stop"}"#);
    start(&env, "c3", Binding::Scratch, None);
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let ids: Vec<_> = index
        .sessions()
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, ["c3"]);
    let mut other_index = Index::open(&other_ws, &env.dirs).unwrap();
    other_index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let ids: Vec<_> = other_index
        .sessions()
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, ["c1"]);
}

#[test]
fn removed_logs_drop_their_sessions_and_prefixes_resolve() {
    let env = Env::new();
    start(&env, "d1abc", Binding::Scratch, None);
    start(&env, "d1xyz", Binding::Scratch, None);
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync_sessions(&env.dirs, &[]).unwrap();
    assert_eq!(index.session("d1a").unwrap().id, "d1abc");
    assert!(matches!(
        index.session("d1"),
        Err(kiln_core::Error::AmbiguousSessionId { .. })
    ));
    assert!(matches!(
        index.session("zzz"),
        Err(kiln_core::Error::SessionNotFound(_))
    ));
    fs::remove_file(log(&env, "d1abc")).unwrap();
    let r = index.sync_sessions(&env.dirs, &[]).unwrap();
    assert_eq!(r.removed, 1);
    assert_eq!(index.sessions().unwrap().len(), 1);
}

#[test]
fn partial_trailing_line_waits_for_its_end() {
    let env = Env::new();
    start(&env, "e1", Binding::Scratch, None);
    let path = log(&env, "e1");
    let whole = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"e1\",\"payload\":{{\"hook_event_name\":\"Stop\"}}}}\n",
        format_ts(ts(1))
    );
    let (head, rest) = whole.split_at(25);
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str(head);
    fs::write(&path, &text).unwrap();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync_sessions(&env.dirs, &[]).unwrap();
    assert_eq!(index.session("e1").unwrap().events, 0);
    text.push_str(rest);
    fs::write(&path, text).unwrap();
    index.sync_sessions(&env.dirs, &[]).unwrap();
    let s = index.session("e1").unwrap();
    assert_eq!((s.events, s.skipped_lines), (1, 0));
}

#[test]
fn an_own_builder_is_used_by_a_session_and_a_ghost() {
    let env = Env::new();
    let settings = Settings {
        playwright_mcp_command: String::new(),
        ..Settings::default()
    };
    let cwd = env.ws.root();
    fs::create_dir_all(cwd.join(".claude/agents")).unwrap();
    fs::write(
        cwd.join(".claude/agents/builder.md"),
        "---\nname: builder\ndescription: d\n---\n",
    )
    .unwrap();
    let hook = cwd.join("kiln-hook");
    let args = |ghost: bool| {
        let opts = StartOptions {
            snapshot: false,
            first_account: Some(First::named(cwd.join("first"))),
            ghost,
            ..StartOptions::default()
        };
        prepare_session_opts(
            &env.ws,
            &env.dirs,
            &settings,
            &hook,
            Binding::Scratch,
            cwd,
            &opts,
        )
        .unwrap()
        .spawn
        .args
    };
    let session = args(false);
    let at = session.iter().position(|a| a == "--plugin-dir").unwrap();
    let kit = std::path::Path::new(&session[at + 1]);
    assert!(kit.join("agents/finder.md").exists());
    assert!(!kit.join("agents/builder.md").exists());
    assert!(!args(true).iter().any(|a| a == "--plugin-dir"));
}

#[test]
fn only_a_session_with_the_switch_on_is_told_to_print_in_full() {
    let env = Env::new();
    let cwd = env.ws.root();
    let hook = cwd.join("kiln-hook");
    let own = cwd.join("first/settings.json");
    fs::create_dir_all(cwd.join("first")).unwrap();
    fs::write(&own, "{}").unwrap();
    let file = |on: bool, scrollback: bool, ghost: bool| {
        let settings = Settings {
            playwright_mcp_command: String::new(),
            claude_folding: on,
            claude_scrollback: scrollback,
            ..Settings::default()
        };
        let opts = StartOptions {
            snapshot: false,
            first_account: Some(First::named(cwd.join("first"))),
            ghost,
            ..StartOptions::default()
        };
        let args = prepare_session_opts(
            &env.ws,
            &env.dirs,
            &settings,
            &hook,
            Binding::Scratch,
            cwd,
            &opts,
        )
        .unwrap()
        .spawn
        .args;
        let at = args.iter().position(|a| a == "--settings").unwrap();
        std::path::PathBuf::from(&args[at + 1])
    };
    let verbose = |path: &std::path::Path| {
        fs::read_to_string(path).is_ok_and(|t| t.contains("\"verbose\": true"))
    };
    let full = file(true, true, false);
    let short = file(false, true, false);
    assert!(verbose(&full));
    assert_ne!(full, short);
    assert!(!verbose(&short));
    // Without Kiln's classic renderer Claude may draw full screen.
    if std::env::var_os(kiln_core::settings::ENV_CLASSIC_RENDERER).is_none() {
        assert!(!verbose(&file(true, false, false)));
    }
    assert!(!verbose(&file(true, true, true)));
    assert_eq!(fs::read_to_string(&own).unwrap(), "{}");
}

#[test]
fn a_resumed_conversation_is_on_the_command_line_and_in_the_log() {
    let env = Env::new();
    let settings = Settings {
        playwright_mcp_command: String::new(),
        ..Settings::default()
    };
    let hook = env.ws.root().join("kiln-hook");
    let start = |resume: &str| {
        let opts = StartOptions {
            snapshot: false,
            resume: Some(resume.to_owned()),
            ..StartOptions::default()
        };
        let cwd = env.ws.root();
        prepare_session_opts(
            &env.ws,
            &env.dirs,
            &settings,
            &hook,
            Binding::Scratch,
            cwd,
            &opts,
        )
    };
    assert!(start("a; rm").is_err());
    let prepared = start("0a1b-2c").unwrap();
    let args = &prepared.spawn.args;
    let at = args.iter().position(|a| a == "--resume").unwrap();
    assert_eq!(args[at + 1], "0a1b-2c");
    assert!(args.iter().any(|a| a == "--settings"));
    let at = args.iter().position(|a| a == "--plugin-dir").unwrap();
    let kit = std::path::Path::new(&args[at + 1]);
    assert!(
        kit.starts_with(env.dirs.data_dir()) && kit.join(".claude-plugin/plugin.json").exists()
    );
    let primer = fs::read_to_string(kiln_core::primer::primer_path(&env.dirs, &prepared.id));
    assert!(primer.unwrap().contains("kiln propose"));
    let id = prepared.id.as_str();
    let text = fs::read_to_string(log(&env, id)).unwrap();
    assert!(text.contains(r#""resumed_from":"0a1b-2c""#), "{text}");
}
