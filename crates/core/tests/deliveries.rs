//! Accepting and dismissing review finding cards (9.2).
#![allow(clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::collections::HashMap;

use common::Env;
use kiln_core::attention::SessionAttention;
use kiln_core::cards::{Card, CardKind, CardOption, CardStore};
use kiln_core::drift::{answer_card, resolve_card};
use kiln_core::review::deliver::{
    Block, DeliveryStatus, DeliveryStore, Env as Env_, Pump, Report, TermFacts, Terminals, Verdict,
};
use kiln_core::session::{Binding, SessionId, SessionRecord, SessionState, workspace_key_of};
use kiln_core::terminal::TextInput;
use serde_json::json;
use time::OffsetDateTime;

const SID: &str = "0000aaaaaaaa00000001";

fn finding(env: &Env, title: &str) -> Card {
    let mut c = Card::new(CardKind::Decision, title, workspace_key_of(&env.ws));
    c.session = Some(SessionId::parse("0000aaaaaaaa00000001").unwrap());
    c.ticket = Some("kiln-3".into());
    c.options = ["accept", "dismiss"]
        .iter()
        .map(|k| CardOption {
            key: (*k).into(),
            label: (*k).into(),
            ..Default::default()
        })
        .collect();
    c.meta = json!({"type":"review_finding","severity":"high","file":"a.rs","line":1,
        "title":title,"detail":"d","suggestion":null});
    CardStore::new(env.dirs.cards_file())
        .append_created(&c)
        .unwrap();
    c
}

#[test]
fn accept_queues_one_delivery_and_resolves_the_card() {
    let env = Env::new();
    let c = finding(&env, "Bug");
    let done = resolve_card(&env.ws, &env.dirs, &c.id, "accept").unwrap();
    assert_eq!(done.resolved.unwrap().option_key, "accept");
    assert!(resolve_card(&env.ws, &env.dirs, &c.id, "accept").is_err());
    assert!(resolve_card(&env.ws, &env.dirs, &c.id, "dismiss").is_err());
    let all = DeliveryStore::for_dirs(&env.dirs).load().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, c.id);
    assert_eq!(all[0].status, DeliveryStatus::Pending);
    assert_eq!(all[0].session.as_deref(), Some("0000aaaaaaaa00000001"));
}

#[test]
fn dismiss_queues_nothing_and_is_recorded() {
    let env = Env::new();
    let c = finding(&env, "Bug");
    resolve_card(&env.ws, &env.dirs, &c.id[..12], "dismiss").unwrap();
    assert!(
        DeliveryStore::for_dirs(&env.dirs)
            .load()
            .unwrap()
            .is_empty()
    );
    let log = CardStore::new(env.dirs.cards_file()).load().unwrap();
    assert_eq!(
        log.cards[0].resolved.as_ref().unwrap().option_key,
        "dismiss"
    );
}

/// At `let env = Env::new();`: The queue write succeeded, the resolution did not: the retry must
/// not queue twice.
#[test]
fn a_queued_but_unresolved_card_can_be_accepted_again() {
    let env = Env::new();
    let c = finding(&env, "Bug");
    DeliveryStore::for_dirs(&env.dirs).queue(&c).unwrap();
    resolve_card(&env.ws, &env.dirs, &c.id, "accept").unwrap();
    assert_eq!(DeliveryStore::for_dirs(&env.dirs).load().unwrap().len(), 1);
}

fn question(env: &Env) -> Card {
    let mut c = Card::new(
        CardKind::Decision,
        "Keep the old API?",
        workspace_key_of(&env.ws),
    );
    c.session = Some(SessionId::parse(SID).unwrap());
    c.options = [
        ("1", "Keep it", "I keep both."),
        ("2", "Drop it", "I delete it."),
    ]
    .iter()
    .map(|(key, label, effect)| CardOption {
        key: (*key).into(),
        label: (*label).into(),
        effect: Some((*effect).into()),
        ..Default::default()
    })
    .collect();
    c.meta = json!({"type": "agent_decision"});
    CardStore::new(env.dirs.cards_file())
        .append_created(&c)
        .unwrap();
    c
}

/// One agent terminal that records what is written to it.
#[derive(Default)]
struct Fake(RefCell<Vec<String>>);

impl Terminals for Fake {
    fn facts(&self, _terminal: u64, _session: &str) -> Option<TermFacts> {
        Some(TermFacts {
            alive: true,
            agent: true,
            bracketed: true,
        })
    }
    fn text_inputs(&self, _terminal: u64) -> Vec<TextInput> {
        Vec::new()
    }
    fn send(&self, _terminal: u64, bytes: &[u8]) -> bool {
        self.0
            .borrow_mut()
            .push(String::from_utf8_lossy(bytes).into_owned());
        true
    }
}

fn session(env: &Env, state: SessionState) -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        id: SID.into(),
        workspace: workspace_key_of(&env.ws),
        binding: Binding::Scratch,
        cwd: String::new(),
        agent: "claude".into(),
        branch: None,
        terminal: Some(1),
        pid: Some(std::process::id()),
        agent_session: None,
        state,
        exit_code: None,
        end_reason: None,
        started_at: now,
        ended_at: None,
        last_event_at: Some(now),
        prompts: 1,
        subagent_events: 0,
        tools: 0,
        events: 1,
        skipped_lines: 0,
        account: None,
    }
}

fn pump(env: &Env, state: SessionState, fake: &Fake) -> Report {
    let sessions = [session(env, state)];
    let idle = SessionAttention {
        idle: true,
        ..Default::default()
    };
    let attention = HashMap::from([(SID.to_owned(), idle)]);
    Pump::default()
        .run(
            &Env_ {
                dirs: &env.dirs,
                sessions: &sessions,
                attention: &attention,
                own_pid: std::process::id(),
                now: OffsetDateTime::now_utc(),
            },
            fake,
            None,
        )
        .unwrap()
}

#[test]
fn each_kind_of_answer_reaches_the_session_as_one_message() {
    for (key, text, want) in [
        ("1", None, "Keep it. I keep both."),
        (
            "2",
            Some("after 2.0"),
            "Drop it. I delete it. Note: after 2.0",
        ),
        ("other", Some("rename it"), "none of the options: rename it"),
        ("decline", None, "declined; do not do any of the options"),
        (
            "decline",
            Some("not now"),
            "declined; do not do any of the options. Note: not now",
        ),
    ] {
        let env = Env::new();
        let c = question(&env);
        let done = answer_card(&env.ws, &env.dirs, &c.id, key, text, false).unwrap();
        assert_eq!(done.resolved.unwrap().text.as_deref(), text);
        let log = CardStore::new(env.dirs.cards_file()).load().unwrap();
        assert_eq!(
            log.cards[0].resolved.as_ref().unwrap().text.as_deref(),
            text
        );
        let fake = Fake::default();
        assert_eq!(pump(&env, SessionState::Running, &fake).sent.len(), 1);
        let message = format!("Answer to your question \"Keep the old API?\": {want}");
        assert_eq!(*fake.0.borrow(), [format!("\x1b[200~{message}\x1b[201~\r")]);
    }
}

/// At `let mut f = f;`: The finding was accepted by a Session with the same terminal.
#[test]
fn answers_go_before_findings_in_one_paste() {
    let env = Env::new();
    let f = finding(&env, "Bug");
    let mut f = f;
    f.session = Some(SessionId::parse(SID).unwrap());
    DeliveryStore::for_dirs(&env.dirs).queue(&f).unwrap();
    let c = question(&env);
    resolve_card(&env.ws, &env.dirs, &c.id, "1").unwrap();
    let fake = Fake::default();
    pump(&env, SessionState::Running, &fake);
    let written = fake.0.borrow();
    assert_eq!(written.len(), 1);
    let answer = written[0].find("Answer to your question").unwrap();
    let heading = written[0].find("Code review finding for your").unwrap();
    assert!(answer < heading && heading < written[0].find("[high]").unwrap());
}

#[test]
fn an_ended_session_keeps_the_answer_pending() {
    let env = Env::new();
    let c = question(&env);
    resolve_card(&env.ws, &env.dirs, &c.id, "1").unwrap();
    let fake = Fake::default();
    let report = pump(&env, SessionState::Ended, &fake);
    assert_eq!(report.pending[&c.id], Verdict::Blocked(Block::Ended));
    assert!(fake.0.borrow().is_empty());
}

#[test]
fn bad_answers_leave_the_card_open_and_queue_nothing() {
    let env = Env::new();
    let c = question(&env);
    let long = "x".repeat(1001);
    for (key, text) in [
        ("other", None),
        ("other", Some("  ")),
        ("3", None),
        ("1", Some(long.as_str())),
    ] {
        assert!(answer_card(&env.ws, &env.dirs, &c.id, key, text, false).is_err());
    }
    let f = finding(&env, "Bug");
    assert!(answer_card(&env.ws, &env.dirs, &f.id, "dismiss", Some("why"), false).is_err());
    assert!(answer_card(&env.ws, &env.dirs, &f.id, "decline", None, false).is_err());
    let deliveries = DeliveryStore::for_dirs(&env.dirs).load().unwrap();
    assert!(deliveries.is_empty());
    let log = CardStore::new(env.dirs.cards_file()).load().unwrap();
    assert_eq!(log.open().count(), 2);
}

#[test]
fn put_aside_keeps_the_card_open_and_can_be_undone() {
    let env = Env::new();
    let c = question(&env);
    let store = CardStore::new(env.dirs.cards_file());
    assert!(store.put_aside(&c.id[..12], true).unwrap().put_aside);
    let log = store.load().unwrap();
    assert!(log.cards[0].put_aside && log.cards[0].is_open());
    assert!(!store.put_aside(&c.id, false).unwrap().put_aside);
    assert!(!store.load().unwrap().cards[0].put_aside);
    resolve_card(&env.ws, &env.dirs, &c.id, "1").unwrap();
    assert!(store.put_aside(&c.id, true).is_err());
}
