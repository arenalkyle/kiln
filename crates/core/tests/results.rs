//! Session result Info cards: extraction, raising, attaching (8.1).
#![allow(clippy::unwrap_used)]

mod common;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::Env;
use kiln_core::cards::{Card, CardKind, CardStore};
use kiln_core::drift::resolve_card;
use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::index::{Index, SyncOptions};
use kiln_core::result::{
    self, FilesFact, HandIn, ResultSource, TRANSCRIPT_TAIL, extract_from_log, facts_line,
    last_assistant_text,
};
use kiln_core::result_record::{ResultDraft, ResultFacts};
use kiln_core::session::{Binding, StartOptions, prepare_session_opts, workspace_key_of};
use kiln_core::ticket::{TicketId, create_ticket};
use kiln_core::ticket_prefs::set_result_cards;
use kiln_core::{Dirs, Settings, Workspace};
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
    set_result_cards(&env.dirs, &env.ws, &id, false).unwrap();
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

    dismiss_at_test_time(&env, &c.id);
    assert!(results(&sync(&env, &mut index)).is_empty());
}

#[test]
fn the_setting_turns_automatic_cards_off() {
    let (env, mut index, id) = setup();
    Settings {
        result_cards: false,
        ..Settings::default()
    }
    .save_to(&env.dirs)
    .unwrap();
    run_session(&env, S, Binding::Ticket(id.clone()), Some("a"));
    assert!(results(&sync(&env, &mut index)).is_empty());

    Settings::default().save_to(&env.dirs).unwrap();
    let cards = sync(&env, &mut index);
    let made = results(&cards);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].ticket.as_deref(), Some(id.as_str()));
    let labels: Vec<&str> = made[0].options.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["Attach to Working Doc", "Got it"]);
}

#[test]
fn external_tickets_toggle_by_id() {
    let (env, mut index, _) = setup();
    let b = Binding::External {
        id: "UX-7".into(),
        url: "https://x.test/UX-7".into(),
    };
    run_session(&env, S, b, Some("done"));
    set_result_cards(&env.dirs, &env.ws, "UX-7", false).unwrap();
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

fn dismiss_at_test_time(env: &Env, card: &str) {
    CardStore::new(env.dirs.cards_file())
        .append_resolved(card, "dismiss", ts(120))
        .unwrap();
}

fn ux() -> (Env, Index) {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::init(tmp.path().join("ws"), "ux").unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let env = Env {
        _tmp: tmp,
        ws,
        dirs,
    };
    let make = |parent: Option<&TicketId>| create_ticket(&env.ws, "t", parent).unwrap().id;
    let one = make(None);
    let phase = make(Some(&one));
    make(Some(&one));
    make(Some(&phase));
    make(Some(&phase));
    make(None);
    let mut index = Index::open(&env.ws, &env.dirs).unwrap();
    index.sync().unwrap();
    (env, index)
}

fn tid(text: &str) -> TicketId {
    TicketId::parse(text).unwrap()
}

fn bound(id: &str) -> Binding {
    Binding::Ticket(id.into())
}

fn running(env: &Env, id: &str, binding: Binding) {
    start(env, id, binding);
    hook(
        env,
        id,
        1,
        json!({"hook_event_name": "UserPromptSubmit", "prompt": "go"}),
    );
}

fn finish(env: &Env, id: &str) {
    hook(
        env,
        id,
        61,
        json!({"hook_event_name": "SessionEnd", "reason": "other"}),
    );
}

fn hand(env: &Env, index: &mut Index, id: &str, draft: serde_json::Value) -> Vec<Card> {
    index.sync_sessions(&env.dirs, &[]).unwrap();
    let session = index
        .sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.id.as_str() == id)
        .unwrap();
    let draft: ResultDraft = serde_json::from_value(draft).unwrap();
    let store = CardStore::new(env.dirs.cards_file());
    match result::hand_in(
        &store,
        &env.ws,
        index,
        &session,
        &draft,
        env.ws.root(),
        true,
    )
    .unwrap()
    {
        HandIn::Written(cards) => cards,
        other => panic!("{other:?}"),
    }
}

fn stored(env: &Env) -> Vec<Card> {
    CardStore::new(env.dirs.cards_file())
        .load()
        .unwrap()
        .cards
        .into_iter()
        .filter(result::is_result)
        .collect()
}

fn facts(card: &Card) -> &ResultFacts {
    &card.result.as_ref().unwrap().facts
}

fn keys(card: &Card) -> Vec<&str> {
    card.options.iter().map(|o| o.key.as_str()).collect()
}

fn usage(env: &Env, id: &str, model: &str) {
    let dir = env.ws.usage_dir();
    fs::create_dir_all(&dir).unwrap();
    let record = json!({"v": 1, "session": id, "ticket": "ux-2",
        "updated": "2027-01-15T08:00:00.000Z",
        "models": {model: {"input": 1_000_000, "output": 100_000,
            "cache_write": 0, "cache_read": 0}}});
    fs::write(dir.join(format!("{id}.json")), record.to_string()).unwrap();
}

#[test]
fn a_card_sits_at_the_lowest_ticket_holding_all_work() {
    let (_env, index) = ux();
    let at = |ids: &[&str]| {
        let ids: Vec<TicketId> = ids.iter().map(|i| tid(i)).collect();
        result::home(&index, &ids)
    };
    assert_eq!(
        at(&["ux-1.1.1"]),
        [(Some(tid("ux-1.1.1")), vec![tid("ux-1.1.1")])]
    );
    assert_eq!(
        at(&["ux-1.1.1", "ux-1.1.2"]),
        [(Some(tid("ux-1.1")), vec![tid("ux-1.1.1"), tid("ux-1.1.2")])]
    );
    assert_eq!(
        at(&["ux-1.1.1", "ux-1.2"]),
        [(Some(tid("ux-1")), vec![tid("ux-1.1.1"), tid("ux-1.2")])]
    );
    assert_eq!(
        at(&["ux-1.1.1", "ux-2"]),
        [
            (Some(tid("ux-1.1.1")), vec![tid("ux-1.1.1")]),
            (Some(tid("ux-2")), vec![tid("ux-2")])
        ]
    );
    assert_eq!(at(&[]), [(None, vec![])]);
}

#[test]
fn scratch_gets_a_card_only_with_changes_or_a_result() {
    let (env, mut index) = ux();
    let tmp = tempfile::tempdir().unwrap();
    let cfg = tmp.path().join("gitconfig");
    fs::write(
        &cfg,
        "[user]\n\tname = Test\n\temail = test@example.test\n[init]\n\tdefaultBranch = main\n\
         [commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n",
    )
    .unwrap();
    let vars: Vec<(OsString, OsString)> = vec![
        ("GIT_CONFIG_GLOBAL".into(), cfg.into_os_string()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ];
    kiln_core::git::set_extra_env(vars.clone());
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        let done = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .envs(vars.iter().map(|(k, v)| (k, v)))
            .status()
            .unwrap();
        assert!(done.success());
    }
    let settings = Settings {
        agent_command: "agent-x".into(),
        ..Settings::default()
    };
    let mut scratch = |file: Option<&str>| {
        let id = prepare_session_opts(
            &env.ws,
            &env.dirs,
            &settings,
            Path::new("kiln-hook"),
            Binding::Scratch,
            &repo,
            &StartOptions::default(),
        )
        .unwrap()
        .id
        .to_string();
        let now = OffsetDateTime::now_utc();
        let prompt = format!(
            "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{}}}\n",
            format_ts(now),
            json!({"hook_event_name": "UserPromptSubmit", "prompt": "go"})
        );
        append_line(&log(&env, &id), &prompt).unwrap();
        if let Some(name) = file {
            fs::write(repo.join(name), "new\n").unwrap();
        }
        let exit = KilnEvent::TerminalExited { code: Some(0) };
        append_line(&log(&env, &id), &kiln_line(&id, now, &exit)).unwrap();
        index
            .sync_sessions_and_cards(&env.dirs, &[], &SyncOptions::default())
            .unwrap();
    };
    scratch(None);
    assert_eq!(stored(&env).len(), 0);
    scratch(Some("new.txt"));
    let made = stored(&env);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].ticket, None);
    assert_eq!(keys(&made[0]), ["dismiss"]);
}

#[test]
fn figures_come_from_the_records() {
    let (env, mut index) = ux();
    usage(&env, S, "claude-sonnet-5-6");
    run_session(&env, S, bound("ux-2"), Some("done"));
    sync(&env, &mut index);
    let made = stored(&env);
    let f = facts(&made[0]);
    assert_eq!(f.tokens, Some(1_100_000));
    assert_eq!(f.cost_micros, Some(3_000_000));
    assert_eq!(f.prices.as_deref(), Some("2026-12-24"));
    assert_eq!(f.checks, None);
}

#[test]
fn an_unpriced_model_leaves_cost_out() {
    let (env, mut index) = ux();
    usage(&env, S, "x-1");
    run_session(&env, S, bound("ux-2"), Some("done"));
    sync(&env, &mut index);
    let made = stored(&env);
    let f = facts(&made[0]);
    assert_eq!(f.cost_micros, None);
    assert_eq!(f.prices, None);
    assert_eq!(f.tokens, Some(1_100_000));
}

#[test]
fn unrelated_tickets_share_the_cost_once() {
    let (env, mut index) = ux();
    usage(&env, S, "claude-sonnet-5-6");
    running(&env, S, bound("ux-2"));
    let cards = hand(
        &env,
        &mut index,
        S,
        json!({"headline": "Two things", "outcome": "done", "parts": [
            {"headline": "a", "outcome": "done", "ticket": "ux-1.1"},
            {"headline": "b", "outcome": "done", "ticket": "ux-2"}]}),
    );
    assert_eq!(cards.len(), 2);
    finish(&env, S);
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made.len(), 2);
    assert_eq!(made[0].ticket.as_deref(), Some("ux-1.1"));
    assert_eq!(made[1].ticket.as_deref(), Some("ux-2"));
    assert_eq!(facts(&made[0]).cost_micros, Some(3_000_000));
    assert!(!facts(&made[0]).shared);
    assert_eq!(facts(&made[1]).cost_micros, None);
    assert_eq!(facts(&made[1]).tokens, None);
    assert!(facts(&made[1]).shared);
}

#[test]
fn later_work_joins_until_got_it() {
    let (env, mut index) = ux();
    run_session(&env, S, bound("ux-2"), Some("one"));
    sync(&env, &mut index);
    run_session(&env, S2, bound("ux-2"), Some("two"));
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made.len(), 1);
    assert_eq!(facts(&made[0]).sessions, [S, S2]);
    assert_eq!(made[0].body_md, "two");
    dismiss_at_test_time(&env, &made[0].id);
    let third = "0000aaaaaaaa00000003";
    run_session(&env, third, bound("ux-2"), Some("three"));
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made.len(), 2);
    assert_eq!(facts(&made[1]).sessions, [third]);
}

const OTHER: &str = "0000bbbbbbbb00000002";

fn joined(env: &Env, index: &mut Index, second: &str, message: Option<&str>) {
    run_session(env, S, bound("ux-2"), Some("one"));
    sync(env, index);
    run_session(env, second, bound("ux-2"), message);
    sync(env, index);
}

#[test]
fn a_join_without_a_message_attaches_under_the_older_session() {
    let (env, mut index) = ux();
    run_session(&env, S, bound("ux-2"), Some("one"));
    sync(&env, &mut index);
    let mut old = stored(&env).remove(0);
    old.meta.as_object_mut().unwrap().remove("text_session");
    CardStore::new(env.dirs.cards_file())
        .append_result(&old)
        .unwrap();
    run_session(&env, OTHER, bound("ux-2"), None);
    sync(&env, &mut index);
    let made = stored(&env).remove(0);
    assert_eq!(facts(&made).sessions, [S, OTHER]);
    resolve_card(&env.ws, &env.dirs, &made.id, "attach").unwrap();
    let doc = fs::read_to_string(env.ws.tickets_dir().join("ux-2").join("doc.md")).unwrap();
    assert!(doc.contains("## Result: Session 0000aaaaaaaa"), "{doc}");
    assert!(!doc.contains("0000bbbbbbbb"), "{doc}");
}

#[test]
fn attaching_one_session_leaves_a_joined_card_open() {
    let (env, mut index) = ux();
    joined(&env, &mut index, S2, Some("two"));
    kiln_core::attach::attach_session(&index, &env.dirs, S).unwrap();
    assert!(stored(&env)[0].is_open());
}

fn work_again(env: &Env, id: &str, message: &str) {
    hook(
        env,
        id,
        70,
        json!({"hook_event_name": "UserPromptSubmit", "prompt": "more"}),
    );
    hook(
        env,
        id,
        80,
        json!({"hook_event_name": "Stop", "last_assistant_message": message}),
    );
}

fn doubled_usage(env: &Env, id: &str) {
    let path = env.ws.usage_dir().join(format!("{id}.json"));
    let text = fs::read_to_string(&path).unwrap();
    fs::write(path, text.replace("1000000", "2100000")).unwrap();
}

#[test]
fn a_settled_session_that_works_again_updates_its_card() {
    let (env, mut index) = ux();
    usage(&env, S, "claude-sonnet-5-6");
    run_session(&env, S, bound("ux-2"), Some("one"));
    sync(&env, &mut index);
    assert_eq!(facts(&stored(&env)[0]).tokens, Some(1_100_000));
    doubled_usage(&env, S);
    work_again(&env, S, "more");
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].body_md, "more");
    assert_eq!(facts(&made[0]).tokens, Some(2_200_000));
    let cards = env.dirs.cards_file();
    let length = fs::metadata(&cards).unwrap().len();
    sync(&env, &mut index);
    assert_eq!(fs::metadata(&cards).unwrap().len(), length);
}

#[test]
fn working_again_on_a_joined_card_counts_no_figure_twice() {
    let (env, mut index) = ux();
    usage(&env, S, "claude-sonnet-5-6");
    usage(&env, S2, "claude-sonnet-5-6");
    joined(&env, &mut index, S2, Some("two"));
    assert_eq!(facts(&stored(&env)[0]).tokens, Some(2_200_000));
    doubled_usage(&env, S);
    work_again(&env, S, "more");
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made[0].body_md, "more");
    assert_eq!(facts(&made[0]).tokens, Some(3_300_000));
}

#[test]
fn a_dismissed_card_hands_its_cost_to_the_open_one() {
    let (env, mut index) = ux();
    usage(&env, S, "claude-sonnet-5-6");
    running(&env, S, bound("ux-2"));
    let cards = hand(
        &env,
        &mut index,
        S,
        json!({"headline": "Two things", "outcome": "done", "parts": [
            {"headline": "a", "outcome": "done", "ticket": "ux-1.1"},
            {"headline": "b", "outcome": "done", "ticket": "ux-2"}]}),
    );
    dismiss_at_test_time(&env, &cards[0].id);
    finish(&env, S);
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made.len(), 2);
    assert_eq!(facts(&made[1]).cost_micros, Some(3_000_000));
    assert!(!facts(&made[1]).shared);
}

fn labelled(from: usize, to: usize) -> serde_json::Value {
    let parts: Vec<serde_json::Value> = (from..to)
        .map(|i| json!({"headline": "h", "label": format!("p{i}")}))
        .collect();
    json!({"headline": "Parts", "parts": parts})
}

#[test]
fn a_part_after_the_places_wrap_takes_the_oldest_one() {
    let (env, mut index) = ux();
    running(&env, S, bound("ux-2"));
    for (from, to) in [(0, 20), (20, 39), (39, 40), (40, 41)] {
        hand(&env, &mut index, S, labelled(from, to));
    }
    let made = stored(&env).remove(0);
    let labels: Vec<&str> = made
        .result
        .as_ref()
        .unwrap()
        .parts
        .iter()
        .map(|p| p.label.as_deref().unwrap())
        .collect();
    assert_eq!(labels.len(), 20);
    assert_eq!(labels[0], "p40");
    assert_eq!(labels[19], "p39");
}

#[test]
fn a_shared_session_does_not_hide_the_paying_sessions_cost() {
    let (env, mut index) = ux();
    usage(&env, S, "claude-sonnet-5-6");
    usage(&env, S2, "claude-sonnet-5-6");
    running(&env, S, bound("ux-2"));
    hand(
        &env,
        &mut index,
        S,
        json!({"headline": "Two things", "outcome": "done", "parts": [
            {"headline": "a", "outcome": "done", "ticket": "ux-1.1"},
            {"headline": "b", "outcome": "done", "ticket": "ux-2"}]}),
    );
    finish(&env, S);
    sync(&env, &mut index);
    run_session(&env, S2, bound("ux-2"), Some("two"));
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(facts(&made[1]).sessions, [S, S2]);
    assert_eq!(facts(&made[1]).tokens, Some(1_100_000));
    assert_eq!(facts(&made[1]).cost_micros, Some(3_000_000));
    doubled_usage(&env, S2);
    work_again(&env, S2, "more");
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(facts(&made[1]).tokens, Some(2_200_000));
    assert_eq!(facts(&made[1]).cost_micros, Some(5_200_000));
}

#[test]
fn a_card_waits_while_another_of_its_sessions_runs() {
    let (env, mut index) = ux();
    usage(&env, S, "claude-sonnet-5-6");
    usage(&env, S2, "claude-sonnet-5-6");
    run_session(&env, S, bound("ux-2"), Some("one"));
    sync(&env, &mut index);
    running(&env, S2, bound("ux-2"));
    hand(&env, &mut index, S2, json!({"headline": "two"}));
    let mark = stored(&env)[0].meta["settled_at"][S].clone();
    doubled_usage(&env, S);
    work_again(&env, S, "more");
    let cards = env.dirs.cards_file();
    let length = fs::metadata(&cards).unwrap().len();
    sync(&env, &mut index);
    assert_eq!(stored(&env)[0].meta["settled_at"][S], mark);
    assert_eq!(fs::metadata(&cards).unwrap().len(), length);
    finish(&env, S2);
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made.len(), 1);
    assert_ne!(made[0].meta["settled_at"][S], mark);
    assert_eq!(facts(&made[0]).tokens, Some(3_300_000));
}

#[test]
fn attaching_a_session_waits_for_the_cards_lock() {
    let (env, mut index) = ux();
    run_session(&env, S, bound("ux-2"), Some("one"));
    index.sync_sessions(&env.dirs, &[]).unwrap();
    let lock = env.dirs.cards_file().with_extension("lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = fs::File::create(&lock).unwrap();
    held.lock().unwrap();
    let dirs = env.dirs.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let attaching = std::thread::spawn(move || {
        tx.send(kiln_core::attach::attach_session(&index, &dirs, S).is_ok())
    });
    let early = rx.recv_timeout(std::time::Duration::from_secs(3));
    let written = env.ws.tickets_dir().join("ux-2").join("doc.md").exists();
    drop(held);
    attaching.join().unwrap().unwrap();
    assert!(early.is_err() && !written);
    assert_eq!(rx.recv(), Ok(true));
}

fn traced_repo(tmp: &Path) -> (PathBuf, PathBuf) {
    let cfg = tmp.join("gitconfig");
    fs::write(
        &cfg,
        "[user]\n\tname = Test\n\temail = test@example.test\n[init]\n\tdefaultBranch = main\n\
         [commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n",
    )
    .unwrap();
    let trace = tmp.join("trace.log");
    let vars: Vec<(OsString, OsString)> = vec![
        ("GIT_CONFIG_GLOBAL".into(), cfg.into_os_string()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_TRACE".into(), trace.clone().into_os_string()),
    ];
    assert!(kiln_core::git::set_extra_env(vars.clone()));
    let repo = tmp.join("repo");
    fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        let done = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .envs(vars.iter().map(|(k, v)| (k, v)))
            .status()
            .unwrap();
        assert!(done.success());
    }
    (repo, trace)
}

fn settings(result_cards: bool) -> Settings {
    Settings {
        agent_command: "agent-x".into(),
        result_cards,
        ..Settings::default()
    }
}

fn payload(env: &Env, id: &str, at: OffsetDateTime, payload: serde_json::Value) {
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
        format_ts(at)
    );
    append_line(&log(env, id), &line).unwrap();
}

fn exited(env: &Env, repo: &Path, binding: Binding, now: OffsetDateTime) -> String {
    let id = prepare_session_opts(
        &env.ws,
        &env.dirs,
        &settings(false),
        Path::new("kiln-hook"),
        binding,
        repo,
        &StartOptions::default(),
    )
    .unwrap()
    .id
    .to_string();
    payload(
        env,
        &id,
        now,
        json!({"hook_event_name": "UserPromptSubmit", "prompt": "go"}),
    );
    let exit = KilnEvent::TerminalExited { code: Some(0) };
    append_line(&log(env, &id), &kiln_line(&id, now, &exit)).unwrap();
    id
}

fn diff_count(trace: &Path) -> usize {
    let text = fs::read_to_string(trace).unwrap_or_default();
    text.matches("git diff --").count()
}

#[test]
fn settled_sessions_that_work_again_are_diffed_without_the_lock() {
    let (env, mut index) = ux();
    let tmp = tempfile::tempdir().unwrap();
    let (repo, trace) = traced_repo(tmp.path());
    settings(false).save_to(&env.dirs).unwrap();
    let now = OffsetDateTime::now_utc();
    let first = exited(&env, &repo, bound("ux-2"), now);
    exited(&env, &repo, bound("ux-2"), now);
    index
        .sync_sessions_and_cards(&env.dirs, &[], &SyncOptions::default())
        .unwrap();
    settings(true).save_to(&env.dirs).unwrap();
    let away = tmp.path().join("away");
    fs::rename(repo.join(".git"), &away).unwrap();
    result::raise(&index, &env.dirs, now).unwrap();
    fs::rename(&away, repo.join(".git")).unwrap();
    assert_eq!(stored(&env).len(), 1);
    assert_eq!(facts(&stored(&env)[0]).files, None);

    let later = now + time::Duration::seconds(10);
    payload(&env, &first, later, json!({"hook_event_name": "Stop"}));
    let without_results = SyncOptions {
        results: false,
        ..SyncOptions::default()
    };
    index
        .sync_sessions_and_cards(&env.dirs, &[], &without_results)
        .unwrap();
    let before = diff_count(&trace);
    let lock = env.dirs.cards_file().with_extension("lock");
    let held = fs::File::create(&lock).unwrap();
    held.lock().unwrap();
    let dirs = env.dirs.clone();
    let raising = std::thread::spawn(move || {
        result::raise(&index, &dirs, now).unwrap();
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while diff_count(&trace) == before && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    std::thread::sleep(std::time::Duration::from_secs(3));
    let unlocked = diff_count(&trace);
    drop(held);
    raising.join().unwrap();
    assert!(unlocked > before, "no diff while the lock was held");
    assert_eq!(diff_count(&trace), unlocked, "a diff under the lock");
    assert!(facts(&stored(&env)[0]).files.is_some());
}

#[test]
fn an_unchanged_scratch_session_is_diffed_once_and_without_the_lock() {
    let (env, mut index) = ux();
    let tmp = tempfile::tempdir().unwrap();
    let (repo, trace) = traced_repo(tmp.path());
    settings(false).save_to(&env.dirs).unwrap();
    let now = OffsetDateTime::now_utc();
    exited(&env, &repo, Binding::Scratch, now);
    index
        .sync_sessions_and_cards(&env.dirs, &[], &SyncOptions::default())
        .unwrap();
    settings(true).save_to(&env.dirs).unwrap();

    let diffs = || diff_count(&trace);
    let before = diffs();
    let lock = env.dirs.cards_file().with_extension("lock");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    let held = fs::File::create(&lock).unwrap();
    held.lock().unwrap();
    let dirs = env.dirs.clone();
    let raising = std::thread::spawn(move || {
        result::raise(&index, &dirs, now).unwrap();
        (index, dirs)
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while diffs() == before && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let unlocked = diffs();
    drop(held);
    let (index, dirs) = raising.join().unwrap();
    assert!(unlocked > before, "no diff while the lock was held");
    let once = diffs();
    result::raise(&index, &dirs, now).unwrap();
    assert_eq!(diffs(), once);
    assert_eq!(stored(&env).len(), 0);
}

#[test]
fn a_stored_off_wins_but_a_hand_in_shows() {
    let (env, mut index) = ux();
    set_result_cards(&env.dirs, &env.ws, "ux-2", false).unwrap();
    run_session(&env, S, bound("ux-2"), Some("done"));
    sync(&env, &mut index);
    assert_eq!(stored(&env).len(), 0);
    running(&env, S2, bound("ux-2"));
    hand(
        &env,
        &mut index,
        S2,
        json!({"headline": "Shown", "outcome": "done"}),
    );
    assert_eq!(stored(&env).len(), 1);
}

#[test]
fn an_automatic_join_keeps_what_was_handed_in() {
    let (env, mut index) = ux();
    running(&env, S, bound("ux-2"));
    hand(
        &env,
        &mut index,
        S,
        json!({"headline": "Built x", "outcome": "done"}),
    );
    finish(&env, S);
    sync(&env, &mut index);
    let body = stored(&env)[0].body_md.clone();
    run_session(&env, S2, bound("ux-2"), Some("Other words"));
    sync(&env, &mut index);
    let made = stored(&env);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].title, "Built x");
    assert_eq!(made[0].body_md, body);
    assert_eq!(made[0].meta["handed"], true);
    let record = made[0].result.as_ref().unwrap();
    assert_eq!(record.content.headline, "Built x");
    assert_eq!(record.facts.sessions, [S, S2]);
}

#[test]
fn a_deleted_ticket_falls_back() {
    for (gone, binding, left) in [
        ("ux-1.2", bound("ux-2"), Some("ux-2")),
        ("ux-1.2", Binding::Scratch, None),
    ] {
        let (env, mut index) = ux();
        running(&env, S, binding);
        hand(
            &env,
            &mut index,
            S,
            json!({"headline": "h", "outcome": "done", "ticket": gone}),
        );
        fs::remove_file(env.path(&format!("{gone}.md"))).unwrap();
        index.sync().unwrap();
        finish(&env, S);
        sync(&env, &mut index);
        let made = stored(&env);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].ticket.as_deref(), left);
    }
}

#[test]
fn a_resolve_waits_for_the_cards_lock() {
    let (env, mut index) = ux();
    fs::write(env.ws.root().join("shot.png"), b"\x89PNG\r\n\x1a\n0000").unwrap();
    let draft = json!({"headline": "h", "outcome": "done",
        "pictures": [{"path": "shot.png", "caption": "c"}]});
    running(&env, S, bound("ux-2"));
    let first = hand(&env, &mut index, S, draft.clone()).remove(0);
    let picture = env
        .ws
        .root()
        .join(".kiln/cards")
        .join(&first.id)
        .join("1.png");
    assert!(picture.exists());
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(env.dirs.cards_file().with_extension("lock"))
        .unwrap();
    lock.lock().unwrap();
    let (ws, dirs, id) = (env.ws.clone(), env.dirs.clone(), first.id.clone());
    let resolve = std::thread::spawn(move || resolve_card(&ws, &dirs, &id, "dismiss").map(|_| ()));
    std::thread::sleep(std::time::Duration::from_millis(500));
    let waited = !resolve.is_finished() && stored(&env)[0].resolved.is_none();
    drop(lock);
    resolve.join().unwrap().unwrap();
    assert!(waited);
    let second = hand(&env, &mut index, S, draft).remove(0);
    assert_ne!(second.id, first.id);
    assert!(picture.exists());
}

#[test]
fn a_replaced_card_gains_attach_after_a_rebind() {
    let (env, mut index) = ux();
    running(&env, S, Binding::Scratch);
    let first = hand(
        &env,
        &mut index,
        S,
        json!({"headline": "one", "outcome": "done"}),
    )
    .remove(0);
    assert_eq!(keys(&first), ["dismiss"]);
    let rebound = KilnEvent::SessionRebound {
        binding: bound("ux-2"),
    };
    append_line(&log(&env, S), &kiln_line(S, ts(2), &rebound)).unwrap();
    let second = hand(
        &env,
        &mut index,
        S,
        json!({"headline": "two", "outcome": "done"}),
    )
    .remove(0);
    assert_eq!(second.id, first.id);
    assert_eq!(second.ticket.as_deref(), Some("ux-2"));
    assert_eq!(keys(&second), ["attach", "dismiss"]);
    assert_eq!(stored(&env).len(), 1);
}
