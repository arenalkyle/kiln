//! Drift cards and stale Sessions, end to end through the index and the logs.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::time::Duration;

use common::Env;
use kiln_core::cards::CardStore;
use kiln_core::drift::resolve_card;
use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::index::{Index, SyncOptions};
use kiln_core::session::{Binding, SessionState, workspace_key_of};
use kiln_core::ticket::{Ticket, create_ticket};
use kiln_core::{ExternalPrefix, Workspace};
use time::OffsetDateTime;

const S: &str = "0000aaaaaaaa00000001";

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

fn prompt(env: &Env, id: &str, sec: i64, text: &str) {
    let payload = serde_json::json!({"hook_event_name": "UserPromptSubmit", "prompt": text});
    hook(env, id, sec, &payload.to_string());
}

fn start(env: &Env, id: &str, binding: Binding, cwd: &std::path::Path, branch: Option<&str>) {
    kiln(
        env,
        id,
        0,
        &KilnEvent::SessionStarted {
            binding,
            workspace: workspace_key_of(&env.ws),
            cwd: cwd.to_string_lossy().into_owned(),
            agent: "claude".into(),
            branch: branch.map(str::to_owned),
            pid: None,
            resumed_from: None,
        },
    );
}

/// Workspace with Tickets kiln-1 and kiln-2 and an index that has seen them.
fn setup() -> (Env, Index) {
    let env = Env::new();
    create_ticket(&env.ws, "First", None).unwrap();
    create_ticket(&env.ws, "Second", None).unwrap();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    (env, index)
}

fn sync(env: &Env, index: &mut Index) -> Vec<kiln_core::cards::Card> {
    index
        .sync_sessions_and_cards(&env.dirs, &prefixes(), &SyncOptions::default())
        .unwrap()
        .1
}

fn store(env: &Env) -> CardStore {
    CardStore::new(env.dirs.cards_file())
}

fn ticket_session(env: &Env) {
    start(
        env,
        S,
        Binding::Ticket("kiln-1".into()),
        env.ws.root(),
        None,
    );
}

/// At `prompt(&env, S, 3, "and kiln-2 once more");`: The same other ticket again, while the card is
/// open: no second card.
#[test]
fn a_prompt_about_another_ticket_raises_one_decision_card() {
    let (env, mut index) = setup();
    ticket_session(&env);
    prompt(&env, S, 1, "Let's do kiln-1 first");
    assert!(sync(&env, &mut index).is_empty(), "own ticket is no drift");
    prompt(&env, S, 2, "Now fix kiln-2 please\nmore text");
    let cards = sync(&env, &mut index);
    assert_eq!(cards.len(), 1);
    let c = &cards[0];
    assert!(c.title.ends_with("now working on kiln-2?"), "{}", c.title);
    assert_eq!(
        c.answer.as_deref(),
        Some("The latest prompt mentions kiln-2, but this Session is on kiln-1.")
    );
    let recommended: Vec<&str> = c
        .options
        .iter()
        .filter(|o| o.recommended)
        .map(|o| o.key.as_str())
        .collect();
    assert_eq!(recommended, ["keep"], "a mention in a prompt");
    assert!(c.title.contains(&S[..12]));
    let keys: Vec<&str> = c.options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["rebind", "keep", "discovered"]);
    assert_eq!(c.session.as_ref().unwrap().as_str(), S);
    assert_eq!(c.ticket.as_deref(), Some("kiln-1"));
    assert_eq!(
        store(&env)
            .open_for(&workspace_key_of(&env.ws))
            .unwrap()
            .len(),
        1
    );

    prompt(&env, S, 3, "and kiln-2 once more");
    assert!(sync(&env, &mut index).is_empty());
    prompt(&env, S, 4, "see UX-7");
    let cards = sync(&env, &mut index);
    assert_eq!(cards.len(), 1);
    assert!(cards[0].title.contains("UX-7"));
}

/// At `hook`: Sub-agent events never produce cards.
#[test]
fn nothing_for_sub_agents_scratch_unknown_tickets_or_reads() {
    let (env, mut index) = setup();
    ticket_session(&env);
    start(&env, "scratch1", Binding::Scratch, env.ws.root(), None);
    hook(
        &env,
        S,
        1,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"do kiln-2","agent_id":"sub-1"}"#,
    );
    hook(
        &env,
        S,
        2,
        r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"kiln close kiln-2 --reason x"},"parent_tool_use_id":"t"}"#,
    );
    prompt(&env, S, 3, "kiln-99 does not exist, nor does UXX-1");
    hook(
        &env,
        S,
        4,
        r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"kiln show kiln-2"}}"#,
    );
    hook(
        &env,
        S,
        5,
        r#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"command":"kiln close kiln-2"}}"#,
    );
    prompt(&env, "scratch1", 1, "kiln-2 and UX-3");
    assert!(sync(&env, &mut index).is_empty());
    assert!(store(&env).load().unwrap().cards.is_empty());
}

#[test]
fn a_kiln_command_on_another_ticket_raises_a_card() {
    let (env, mut index) = setup();
    ticket_session(&env);
    hook(
        &env,
        S,
        1,
        r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"cd x && kiln comment kiln-2 \"hi\""}}"#,
    );
    let cards = sync(&env, &mut index);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].meta["source"], "command");
    assert_eq!(cards[0].meta["other"]["id"], "kiln-2");
}

/// At `hook(&env, S, 2, r#"{"hook_event_name":"Stop"}"#);`: Another Stop: still one card.
#[test]
fn a_branch_naming_another_ticket_is_seen_at_stop() {
    if Command::new("git")
        .arg("--version")
        .stdout(Stdio::null())
        .status()
        .is_err()
    {
        eprintln!("skipping: git is not installed");
        return;
    }
    let (env, mut index) = setup();
    let repo = env._tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&repo)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&["checkout", "-q", "-b", "feature/kiln-2-other"]);
    start(
        &env,
        S,
        Binding::Ticket("kiln-1".into()),
        &repo,
        Some("feature/kiln-1-mine"),
    );
    hook(&env, S, 1, r#"{"hook_event_name":"Stop"}"#);
    let cards = sync(&env, &mut index);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].meta["source"], "branch");
    assert_eq!(cards[0].meta["hint"], "feature/kiln-2-other");
    hook(&env, S, 2, r#"{"hook_event_name":"Stop"}"#);
    assert!(sync(&env, &mut index).is_empty());
}

/// At `assert!(resolve_card(&env.ws, &env.dirs, …`: A resolved card cannot be resolved again;
/// unknown options are refused.
///
/// At `assert_eq!(store(&env).load().unwrap().cards.len() …`: A rebuild raises no cards from
/// history.
#[test]
fn keep_suppresses_and_rebind_survives_a_rebuild() {
    let (env, mut index) = setup();
    ticket_session(&env);
    prompt(&env, S, 1, "work on kiln-2");
    let card = sync(&env, &mut index).remove(0);
    let done = resolve_card(&env.ws, &env.dirs, &card.id[..12], "keep").unwrap();
    assert_eq!(done.resolved.as_ref().unwrap().option_key, "keep");
    prompt(&env, S, 2, "still kiln-2");
    assert!(
        sync(&env, &mut index).is_empty(),
        "keep suppresses further cards"
    );
    assert!(resolve_card(&env.ws, &env.dirs, &card.id, "rebind").is_err());
    assert_eq!(
        index.session(S).unwrap().binding,
        Binding::Ticket("kiln-1".into())
    );

    prompt(&env, S, 3, "switch to UX-5");
    let card = sync(&env, &mut index).remove(0);
    assert!(resolve_card(&env.ws, &env.dirs, &card.id, "nope").is_err());
    resolve_card(&env.ws, &env.dirs, &card.id, "rebind").unwrap();
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let want = Binding::External {
        id: "UX-5".into(),
        url: "https://linear.test/UX-5".into(),
    };
    assert_eq!(index.session(S).unwrap().binding, want);
    index.rebuild_sessions(&env.dirs, &prefixes()).unwrap();
    assert_eq!(index.session(S).unwrap().binding, want);
    assert_eq!(store(&env).load().unwrap().cards.len(), 2);
    let text = std::fs::read_to_string(log(&env, S)).unwrap();
    assert!(text.contains("\"type\":\"session_rebound\""));
}

#[test]
fn discovered_creates_a_ticket_and_rebinds_to_it() {
    let (env, mut index) = setup();
    ticket_session(&env);
    let long = "x".repeat(120);
    prompt(&env, S, 1, &format!("  kiln-2 {long}\nsecond line"));
    let card = sync(&env, &mut index).remove(0);
    resolve_card(&env.ws, &env.dirs, &card.id, "discovered").unwrap();
    index.sync().unwrap();
    index.sync_sessions(&env.dirs, &prefixes()).unwrap();
    let bound = index.session(S).unwrap().binding;
    let Binding::Ticket(new_id) = bound else {
        panic!("not bound to a Ticket: {bound:?}");
    };
    assert_eq!(new_id, "kiln-3");
    let t = Ticket::read(&index.resolve(&new_id).unwrap().path).unwrap();
    assert_eq!(
        t.discovered_from
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["kiln-1"]
    );
    assert_eq!(t.title.chars().count(), 80);
    assert!(t.title.starts_with("kiln-2 xxx"));
    let log = store(&env).load().unwrap();
    assert_eq!(log.open().count(), 0);
    let _ = Workspace::open(env.ws.root()).unwrap();
}

fn dead(_: u32) -> bool {
    false
}

fn alive(_: u32) -> bool {
    true
}

fn pid_start(env: &Env, id: &str, pid: Option<u32>, terminal: Option<u64>) {
    kiln(
        env,
        id,
        0,
        &KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: workspace_key_of(&env.ws),
            cwd: "/w".into(),
            agent: "claude".into(),
            branch: None,
            pid,
            resumed_from: None,
        },
    );
    if let Some(t) = terminal {
        kiln(env, id, 1, &KilnEvent::TerminalAttached { terminal: t });
    }
}

fn opts(live: Option<HashSet<u64>>, alive: fn(u32) -> bool, minutes: u64) -> SyncOptions {
    SyncOptions {
        live_terminals: live,
        now: OffsetDateTime::now_utc() + Duration::from_secs(minutes * 60),
        quiet: Duration::from_secs(600),
        alive,
        drift: true,
        git: false,
        results: true,
        scripts: false,
    }
}

/// At `index.rebuild_sessions(&env.dirs, …`: Rebuilding from the logs gives the same answer.
///
/// At `let own = std::process::id();`: Own process: never stale by pid.
#[test]
fn sessions_of_a_dead_kiln_process_end_as_stale() {
    let env = Env::new();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    pid_start(&env, "dead1", Some(4_000_000), Some(1));
    pid_start(&env, "live1", Some(4_000_001), Some(1));
    let alive_odd: fn(u32) -> bool = |p| p == 4_000_001;
    index
        .sync_sessions_and_cards(&env.dirs, &prefixes(), &opts(None, alive_odd, 0))
        .unwrap();
    let dead_s = index.session("dead1").unwrap();
    assert_eq!(dead_s.state, SessionState::Ended);
    assert_eq!(dead_s.end_reason.as_deref(), Some("stale"));
    assert_eq!(
        index.session("live1").unwrap().state,
        SessionState::Starting
    );
    index.rebuild_sessions(&env.dirs, &prefixes()).unwrap();
    assert_eq!(
        index.session("dead1").unwrap().end_reason.as_deref(),
        Some("stale")
    );
    let own = std::process::id();
    pid_start(&env, "own1", Some(own), None);
    index
        .sync_sessions_and_cards(&env.dirs, &prefixes(), &opts(None, dead, 0))
        .unwrap();
    assert_eq!(index.session("own1").unwrap().state, SessionState::Starting);
}

/// At `index`: Not quiet long enough yet.
///
/// At `index`: Quiet for over ten minutes: the Session without its terminal ends, the other stays.
///
/// At `pid_start(&env, "t3", Some(own), Some(9));`: Without a live-terminal list (the CLI) the
/// terminal rule does not apply.
#[test]
fn a_missing_terminal_ends_a_quiet_session_only() {
    let env = Env::new();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    let own = std::process::id();
    pid_start(&env, "t1", Some(own), Some(7));
    pid_start(&env, "t2", Some(own), Some(8));
    let live: HashSet<u64> = [8].into();
    index
        .sync_sessions_and_cards(&env.dirs, &prefixes(), &opts(Some(live.clone()), alive, 1))
        .unwrap();
    assert_eq!(index.session("t1").unwrap().state, SessionState::Starting);
    index
        .sync_sessions_and_cards(&env.dirs, &prefixes(), &opts(Some(live), alive, 11))
        .unwrap();
    assert_eq!(
        index.session("t1").unwrap().end_reason.as_deref(),
        Some("stale")
    );
    assert_eq!(index.session("t2").unwrap().state, SessionState::Starting);
    pid_start(&env, "t3", Some(own), Some(9));
    index
        .sync_sessions_and_cards(&env.dirs, &prefixes(), &opts(None, alive, 11))
        .unwrap();
    assert_eq!(index.session("t3").unwrap().state, SessionState::Starting);
}
