//! Session result Info cards: extraction, raising, attaching (8.1).
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::Env;
use kiln_core::cards::{CardKind, CardStore};
use kiln_core::drift::resolve_card;
use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::index::{Index, SyncOptions};
use kiln_core::result::{
    self, FilesFact, ResultSource, TRANSCRIPT_TAIL, extract_from_log, facts_line,
    last_assistant_text,
};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::ticket::create_ticket;
use kiln_core::ticket_prefs::set_result_cards;
use kiln_core::{Settings, Workspace};
use serde_json::json;
use time::OffsetDateTime;

const S: &str = "0000aaaaaaaa00000001";
const S2: &str = "0000aaaaaaaa00000002";

fn ts(sec: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + sec).unwrap()
}

fn log(env: &Env, id: &str) -> PathBuf {
    env.dirs.events_dir().join(format!("{id}.jsonl"))
}

fn hook(env: &Env, id: &str, sec: i64, payload: serde_json::Value) {
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
        format_ts(ts(sec))
    );
    append_line(&log(env, id), &line).unwrap();
}

fn start(env: &Env, id: &str, binding: Binding) {
    let event = KilnEvent::SessionStarted {
        binding,
        workspace: workspace_key_of(&env.ws),
        cwd: env.ws.root().to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    append_line(&log(env, id), &kiln_line(id, ts(0), &event)).unwrap();
}

/// A Session with a prompt, a Stop carrying `message` (when given), and a SessionEnd.
fn run_session(env: &Env, id: &str, binding: Binding, message: Option<&str>) {
    start(env, id, binding);
    hook(
        env,
        id,
        1,
        json!({"hook_event_name": "UserPromptSubmit", "prompt": "go"}),
    );
    let mut stop = json!({"hook_event_name": "Stop"});
    if let Some(m) = message {
        stop["last_assistant_message"] = json!(m);
    }
    hook(env, id, 60, stop);
    hook(
        env,
        id,
        61,
        json!({"hook_event_name": "SessionEnd", "reason": "other"}),
    );
}

fn opts() -> SyncOptions {
    SyncOptions {
        now: ts(120),
        ..SyncOptions::default()
    }
}

fn sync(env: &Env, index: &mut Index) -> Vec<kiln_core::cards::Card> {
    index
        .sync_sessions_and_cards(&env.dirs, &[], &opts())
        .unwrap()
        .1
}

fn results(cards: &[kiln_core::cards::Card]) -> Vec<&kiln_core::cards::Card> {
    cards.iter().filter(|c| result::is_result(c)).collect()
}

fn setup() -> (Env, Index, String) {
    let env = Env::new();
    let t = create_ticket(&env.ws, "First", None).unwrap();
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    (env, index, t.id.to_string())
}

fn line(v: serde_json::Value) -> String {
    format!("{v}\n")
}

fn assistant(parts: serde_json::Value, sidechain: bool) -> String {
    line(json!({
        "parentUuid": "u-1", "isSidechain": sidechain, "userType": "external",
        "cwd": "/w", "sessionId": "abc", "version": "2.1.0", "type": "assistant",
        "message": {"id": "msg_01", "type": "message", "role": "assistant",
            "model": "claude-sonnet", "content": parts, "stop_reason": "end_turn",
            "usage": {"input_tokens": 3, "output_tokens": 9}},
        "uuid": "u-2", "timestamp": "2027-01-15T08:00:00.000Z"
    }))
}

/// At `text += &assistant(json!([{"type": "text", …`: A sub-agent's message and a system line after
/// it must not win.
fn transcript(dir: &Path) -> PathBuf {
    let path = dir.join("transcript.jsonl");
    let mut text = String::new();
    text += &line(json!({"type": "summary", "summary": "x", "leafUuid": "u"}));
    text += &line(json!({"type": "user", "isSidechain": false,
        "message": {"role": "user", "content": "please do it"}}));
    text += &assistant(json!([{"type": "text", "text": "Earlier text."}]), false);
    text += &assistant(
        json!([{"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "ls"}}]),
        false,
    );
    text += &line(
        json!({"type": "user", "isSidechain": false, "message": {"role": "user",
        "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "a b"}]}}),
    );
    text += &assistant(
        json!([{"type": "thinking", "thinking": "hmm", "signature": "sig"},
               {"type": "text", "text": "Final answer.\n\n- one\n- two"}]),
        false,
    );
    text += &assistant(json!([{"type": "text", "text": "from a sub-agent"}]), true);
    text += &line(json!({"type": "system", "content": "done"}));
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn the_stop_payload_message_wins_and_the_last_stop_counts() {
    let env = Env::new();
    start(&env, S, Binding::Scratch);
    hook(
        &env,
        S,
        1,
        json!({"hook_event_name": "Stop", "last_assistant_message": "first"}),
    );
    hook(
        &env,
        S,
        2,
        json!({"hook_event_name": "Stop", "last_assistant_message": "  second\n"}),
    );
    let r = extract_from_log(&log(&env, S)).unwrap();
    assert_eq!(r.text, "second");
    assert_eq!(r.source, ResultSource::StopPayload);
}

#[test]
fn sub_agent_stops_never_give_a_result() {
    let env = Env::new();
    start(&env, S, Binding::Scratch);
    hook(
        &env,
        S,
        1,
        json!({"hook_event_name": "SubagentStop", "last_assistant_message": "sub result",
               "agent_id": "a1"}),
    );
    hook(
        &env,
        S,
        2,
        json!({"hook_event_name": "Stop", "last_assistant_message": "sub too", "agent_id": "a1"}),
    );
    assert_eq!(extract_from_log(&log(&env, S)), None);
    hook(
        &env,
        S,
        3,
        json!({"hook_event_name": "Stop", "last_assistant_message": "main"}),
    );
    assert_eq!(extract_from_log(&log(&env, S)).unwrap().text, "main");
}

/// At `let s2 = "0000aaaaaaaa00000009";`: The path may only arrive with SessionEnd.
#[test]
fn the_transcript_is_used_when_the_payload_has_no_message() {
    let env = Env::new();
    let tr = transcript(env.ws.root());
    start(&env, S, Binding::Scratch);
    hook(
        &env,
        S,
        1,
        json!({"hook_event_name": "Stop", "transcript_path": tr.to_string_lossy()}),
    );
    let r = extract_from_log(&log(&env, S)).unwrap();
    assert_eq!(r.source, ResultSource::Transcript);
    assert_eq!(r.text, "Final answer.\n\n- one\n- two");
    let s2 = "0000aaaaaaaa00000009";
    start(&env, s2, Binding::Scratch);
    hook(&env, s2, 1, json!({"hook_event_name": "Stop"}));
    hook(
        &env,
        s2,
        2,
        json!({"hook_event_name": "SessionEnd", "transcript_path": tr.to_string_lossy()}),
    );
    assert_eq!(
        extract_from_log(&log(&env, s2)).unwrap().source,
        ResultSource::Transcript
    );
}

/// At `text = …`: Drop the sub-agent and system lines, add garbage and a half-written line.
#[test]
fn a_transcript_with_a_truncated_last_line_or_garbage_is_tolerated() {
    let tmp = tempfile::tempdir().unwrap();
    let path = transcript(tmp.path());
    let mut text = fs::read_to_string(&path).unwrap();
    text = text.lines().take(6).collect::<Vec<_>>().join("\n");
    text.push_str("\nnot json at all\n{\"type\":\"assistant\",\"message\":{\"role\":\"assist");
    fs::write(&path, text).unwrap();
    assert_eq!(
        last_assistant_text(&path).unwrap(),
        "Final answer.\n\n- one\n- two"
    );
    assert_eq!(last_assistant_text(&tmp.path().join("missing.jsonl")), None);
    fs::write(&path, "").unwrap();
    assert_eq!(last_assistant_text(&path), None);
}

/// At `let mut text = assistant(json!([{"type": "text", …`: An early message, then more than 1 MiB
/// of tool noise, then the final message.
///
/// At `let mut only_early = assistant(json!([{"type": …`: With no message in the tail, the early
/// one is out of reach.
#[test]
fn only_the_last_mebibyte_of_a_big_transcript_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("big.jsonl");
    let mut text = assistant(json!([{"type": "text", "text": "ancient"}]), false);
    let noise = line(json!({"type": "user", "message": {"role": "user",
        "content": [{"type": "tool_result", "tool_use_id": "t", "content": "x".repeat(4000)}]}}));
    while (text.len() as u64) < TRANSCRIPT_TAIL * 2 {
        text += &noise;
    }
    text += &assistant(json!([{"type": "text", "text": "recent"}]), false);
    fs::write(&path, &text).unwrap();
    assert_eq!(last_assistant_text(&path).unwrap(), "recent");

    let mut only_early = assistant(json!([{"type": "text", "text": "ancient"}]), false);
    while (only_early.len() as u64) < TRANSCRIPT_TAIL * 2 {
        only_early += &noise;
    }
    fs::write(&path, only_early).unwrap();
    assert_eq!(last_assistant_text(&path), None);
}

#[test]
fn facts_lines_read_well() {
    let f = |d, files, exit, reason| facts_line(d, files, exit, reason);
    assert_eq!(
        f(
            Some(303),
            FilesFact::Changed {
                files: 3,
                added: 40,
                removed: 5
            },
            Some(0),
            None
        ),
        "Duration 5m 03s, 3 files changed (+40 -5), exit 0"
    );
    assert_eq!(
        f(
            Some(42),
            FilesFact::Changed {
                files: 0,
                added: 0,
                removed: 0
            },
            None,
            Some("session end")
        ),
        "Duration 42s, no code changes, ended (session end)"
    );
    assert_eq!(
        f(
            Some(3720),
            FilesFact::Changed {
                files: 1,
                added: 1,
                removed: 0
            },
            Some(2),
            None
        ),
        "Duration 1h 02m, 1 file changed (+1 -0), exit 2"
    );
    assert_eq!(
        f(None, FilesFact::Unknown, None, None),
        "changes unknown (no snapshots), ended"
    );
}

#[test]
fn result_text_is_capped_deterministically() {
    let (short, cut) = result::cap_text("hello", 10);
    assert_eq!((short.as_str(), cut), ("hello", false));
    let (capped, cut) = result::cap_text(&"a".repeat(30), 10);
    assert!(cut);
    assert_eq!(
        capped,
        format!("{}\n\n[20 more characters not shown]", "a".repeat(10))
    );
}

/// At `assert!(results(&sync(&env, &mut …`: Re-syncing, rebuilding and a second process syncing add
/// nothing.
///
/// At `resolve_card(&env.ws, &env.dirs, &c.id, …`: Dismissed cards stay dismissed.
#[test]
fn a_card_is_raised_only_when_the_toggle_is_on_and_never_twice() {
    let (env, mut index, id) = setup();
    run_session(
        &env,
        S,
        Binding::Ticket(id.clone()),
        Some("All **done**.\n\nSecond paragraph."),
    );
    assert!(results(&sync(&env, &mut index)).is_empty());
    assert!(
        CardStore::new(env.dirs.cards_file())
            .load()
            .unwrap()
            .cards
            .is_empty()
    );

    set_result_cards(&env.dirs, &env.ws, &id, true).unwrap();
    let cards = sync(&env, &mut index);
    let made = results(&cards);
    assert_eq!(made.len(), 1);
    let c = made[0];
    assert_eq!(c.kind, CardKind::Info);
    assert_eq!(c.body_md, "All **done**.\n\nSecond paragraph.");
    assert_eq!(c.ticket.as_deref(), Some(id.as_str()));
    assert_eq!(c.session.as_ref().unwrap().as_str(), S);
    assert_eq!(c.title, format!("Session 0000aaaaaaaa finished: {id}"));
    let keys: Vec<&str> = c.options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["attach", "dismiss"]);
    let facts = c.meta["facts"].as_str().unwrap();
    assert!(facts.starts_with("Duration 1m 01s, "), "{facts}");
    assert!(facts.contains("changes unknown"), "{facts}");
    assert!(facts.ends_with("ended (other)"), "{facts}");

    assert!(results(&sync(&env, &mut index)).is_empty());
    index.rebuild_sessions(&env.dirs, &[]).unwrap();
    assert!(results(&sync(&env, &mut index)).is_empty());
    let mut other = Index::open(&env.ws, &env.dirs).unwrap();
    assert!(results(&sync(&env, &mut other)).is_empty());
    let log = CardStore::new(env.dirs.cards_file()).load().unwrap();
    assert_eq!(log.cards.iter().filter(|c| result::is_result(c)).count(), 1);

    resolve_card(&env.ws, &env.dirs, &c.id, "dismiss").unwrap();
    assert!(results(&sync(&env, &mut index)).is_empty());
}

/// At `Settings`: Scratch follows the global Setting.
///
/// At `let keys: Vec<&str> = …`: Scratch cards have nothing to attach to.
#[test]
fn toggles_are_per_ticket_and_scratch_uses_the_setting() {
    let (env, mut index, id) = setup();
    let other = create_ticket(&env.ws, "Second", None)
        .unwrap()
        .id
        .to_string();
    index.sync().unwrap();
    set_result_cards(&env.dirs, &env.ws, &id, true).unwrap();
    run_session(&env, S, Binding::Ticket(other.clone()), Some("a"));
    run_session(&env, S2, Binding::Scratch, Some("b"));
    assert!(results(&sync(&env, &mut index)).is_empty());

    Settings {
        scratch_result_cards: true,
        ..Settings::default()
    }
    .save_to(&env.dirs)
    .unwrap();
    let cards = sync(&env, &mut index);
    let made = results(&cards);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].ticket, None);
    let keys: Vec<&str> = made[0].options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["dismiss"]);
}

#[test]
fn external_tickets_toggle_by_id() {
    let (env, mut index, _) = setup();
    let b = Binding::External {
        id: "UX-7".into(),
        url: "https://x.test/UX-7".into(),
    };
    run_session(&env, S, b, Some("done"));
    assert!(results(&sync(&env, &mut index)).is_empty());
    set_result_cards(&env.dirs, &env.ws, "UX-7", true).unwrap();
    assert_eq!(results(&sync(&env, &mut index)).len(), 1);
}

/// At `start(&env, S2, Binding::Ticket(id.clone()));`: Never ran: the agent failed to start.
///
/// At `let s3 = "0000aaaaaaaa00000003";`: Only a sub-agent spoke before the session ended.
///
/// At `assert_eq!(made.len(), 1);`: The sub-agent's text never reaches a card; the Session has no
/// main-agent message.
///
/// At `let old = "0000aaaaaaaa00000004";`: A Session that ended long ago is not dug up by switching
/// the toggle on later.
#[test]
fn running_failed_and_old_sessions_get_no_card_and_sub_agents_never_do() {
    let (env, mut index, id) = setup();
    set_result_cards(&env.dirs, &env.ws, &id, true).unwrap();
    start(&env, S, Binding::Ticket(id.clone()));
    hook(
        &env,
        S,
        1,
        json!({"hook_event_name": "Stop", "last_assistant_message": "mid"}),
    );
    start(&env, S2, Binding::Ticket(id.clone()));
    append_line(
        &log(&env, S2),
        &kiln_line(
            S2,
            ts(1),
            &KilnEvent::StartFailed {
                error: "no agent".into(),
            },
        ),
    )
    .unwrap();
    let s3 = "0000aaaaaaaa00000003";
    start(&env, s3, Binding::Ticket(id.clone()));
    hook(
        &env,
        s3,
        1,
        json!({"hook_event_name": "SubagentStop", "agent_id": "a",
        "last_assistant_message": "sub result"}),
    );
    hook(&env, s3, 2, json!({"hook_event_name": "SessionEnd"}));
    let cards = sync(&env, &mut index);
    let made = results(&cards);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].session.as_ref().unwrap().as_str(), s3);
    assert_eq!(made[0].body_md, "The agent left no final message.");
    assert_eq!(made[0].meta["has_text"], false);
    let keys: Vec<&str> = made[0].options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["dismiss"]);

    let old = "0000aaaaaaaa00000004";
    run_session(&env, old, Binding::Ticket(id), Some("old"));
    let late = SyncOptions {
        now: ts(0) + time::Duration::days(3),
        ..SyncOptions::default()
    };
    let cards = index
        .sync_sessions_and_cards(&env.dirs, &[], &late)
        .unwrap()
        .1;
    assert!(results(&cards).is_empty());
}

/// At `assert!(resolve_card(&env.ws, &env.dirs, …`: Resolved cards cannot be attached again.
#[test]
fn attaching_from_the_card_appends_to_doc_md_and_resolves_it() {
    let (env, mut index, id) = setup();
    set_result_cards(&env.dirs, &env.ws, &id, true).unwrap();
    let doc = env.ws.tickets_dir().join(&id).join("doc.md");
    fs::create_dir_all(doc.parent().unwrap()).unwrap();
    let original = "# First\r\n\r\nMy own notes, no newline at the end";
    fs::write(&doc, original).unwrap();
    run_session(
        &env,
        S,
        Binding::Ticket(id.clone()),
        Some("The full result."),
    );
    let cards = sync(&env, &mut index);
    let card = results(&cards)[0].clone();
    let done = resolve_card(&env.ws, &env.dirs, &card.id, "attach").unwrap();
    assert_eq!(done.resolved.unwrap().option_key, "attach");
    let after = fs::read_to_string(&doc).unwrap();
    assert!(after.starts_with(original));
    assert!(after[original.len()..].starts_with("\r\n\r\n## Result: Session 0000aaaaaaaa ("));
    assert!(after.contains("The full result."));
    assert!(after.contains("Duration 1m 01s"));
    assert!(resolve_card(&env.ws, &env.dirs, &card.id, "attach").is_err());
}

#[test]
fn attach_session_creates_the_doc_and_resolves_the_open_card() {
    let (env, mut index, id) = setup();
    set_result_cards(&env.dirs, &env.ws, &id, true).unwrap();
    run_session(&env, S, Binding::Ticket(id.clone()), Some("Answer."));
    sync(&env, &mut index);
    let (a, found) = kiln_core::attach::attach_session(&index, &env.dirs, S).unwrap();
    assert!(a.created && !a.redirected);
    assert_eq!(found.text, "Answer.");
    let text = fs::read_to_string(&a.path).unwrap();
    assert!(
        text.starts_with("# First\n\n## Result: Session 0000aaaaaaaa ("),
        "{text}"
    );
    let log = CardStore::new(env.dirs.cards_file()).load().unwrap();
    assert_eq!(log.cards[0].resolved.as_ref().unwrap().option_key, "attach");
    let (again, _) = kiln_core::attach::attach_session(&index, &env.dirs, S).unwrap();
    assert!(again.already);
    start(&env, S2, Binding::Ticket(id));
    index.sync_sessions(&env.dirs, &[]).unwrap();
    assert!(kiln_core::attach::attach_session(&index, &env.dirs, S2).is_err());
}

#[allow(dead_code)]
fn _unused(_: &Workspace) {}
