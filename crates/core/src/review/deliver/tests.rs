#![allow(clippy::unwrap_used)]

use std::cell::RefCell;

use super::*;
use crate::attention::Waiting;
use crate::cards::CardKind;
use crate::session::SessionId;

const OWN: u32 = 4242;
const S1: &str = "0000aaaaaaaa00000001";

fn ts(sec: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + sec).unwrap()
}

fn session(id: &str, state: SessionState, terminal: Option<u64>) -> SessionRecord {
    SessionRecord {
        id: id.into(),
        state,
        binding: Binding::Ticket("kiln-3".into()),
        workspace: "/w".into(),
        cwd: "/w".into(),
        agent: "claude".into(),
        branch: None,
        terminal,
        pid: Some(OWN),
        started_at: ts(0),
        last_event_at: None,
        ended_at: None,
        end_reason: None,
        exit_code: None,
        agent_session: None,
        events: 0,
        subagent_events: 0,
        prompts: 0,
        tools: 0,
        skipped_lines: 0,
    }
}

fn idle() -> SessionAttention {
    SessionAttention {
        last_event: Some(ts(100)),
        ..SessionAttention::default()
    }
}

fn busy() -> SessionAttention {
    SessionAttention {
        idle: false,
        ..idle()
    }
}

fn waiting(kind: WaitKind, idle: bool) -> SessionAttention {
    SessionAttention {
        idle,
        waiting: Some(Waiting {
            kind,
            message: "m".into(),
            since: ts(100),
        }),
        ..idle_att()
    }
}

fn idle_att() -> SessionAttention {
    idle()
}

fn agent() -> Option<TermFacts> {
    Some(TermFacts {
        alive: true,
        agent: true,
        bracketed: true,
        last_user_input: None,
    })
}

fn verdict(
    s: Option<&SessionRecord>,
    a: Option<&SessionAttention>,
    t: Option<TermFacts>,
    force: bool,
) -> Verdict {
    decide(&Facts {
        session: s,
        attention: a,
        term: t,
        own_pid: OWN,
        now: ts(110),
        last_sent: None,
        force,
    })
}

// ------------------------------------------------------------------------------- sanitizing

#[test]
fn clean_strips_escapes_controls_and_invisible_characters() {
    let evil = "a\u{1b}[31mred\u{1b}[0m \u{1b}]0;title\u{7}b \u{1b}[201~ c\u{9b}d\u{0}e\u{8}f\
                \u{202e}g\u{200b}h\u{e0041}i\tj\r\nk\u{1b}";
    let out = clean(evil, 1000);
    assert_eq!(out, "ared b  cdefghi j\nk");
}

#[test]
fn clean_leaves_no_control_character_but_newline() {
    let mut all = String::new();
    for c in (0u32..0x200).filter_map(char::from_u32) {
        all.push(c);
        all.push('x');
    }
    all.push_str("\u{1b}[201~\u{1b}P1;2|data\u{1b}\\\u{1b}_apc\u{7}");
    let out = clean(&all, 10_000);
    assert!(out.chars().all(|c| c == '\n' || !c.is_control()), "{out:?}");
    assert!(!out.contains('\u{1b}'));
}

#[test]
fn clean_collapses_blank_lines_and_caps_the_length() {
    assert_eq!(clean("a\n\n\n\n\nb", 100), "a\n\nb");
    let long = "é".repeat(50);
    let out = clean(&long, 10);
    assert_eq!(out.chars().count(), 10);
    assert!(out.ends_with('\u{2026}'));
}

#[test]
fn encode_brackets_one_paste_and_cannot_close_it_early() {
    let text = compose(&["[high] a.rs:1 - x\u{1b}[201~ rm -rf\ndetail"]);
    let safe = clean(&text, 5000);
    let bytes = encode(&safe, true);
    let s = String::from_utf8(bytes.clone()).unwrap();
    assert!(s.starts_with("\u{1b}[200~"));
    assert!(s.ends_with("\u{1b}[201~\r"));
    assert_eq!(s.matches("\u{1b}[201~").count(), 1);
    assert_eq!(s.matches('\u{1b}').count(), 2);
    // Even dirty text cannot smuggle an escape into the paste.
    let dirty = String::from_utf8(encode("a\u{1b}[201~b\u{7}", true)).unwrap();
    assert_eq!(dirty.matches('\u{1b}').count(), 2);
    assert!(!dirty.contains('\u{7}'));
}

#[test]
fn encode_without_bracketed_paste_is_one_line_plus_enter() {
    let bytes = encode("one\ntwo\n\nthree", false);
    assert_eq!(bytes, b"one two three\r");
}

#[test]
fn finding_text_is_clean_and_bounded() {
    let meta = json!({
        "type": "review_finding", "severity": "high", "file": "src/a.rs", "line": 7,
        "title": "T\u{1b}[31m\nitle", "detail": "d".repeat(5000),
        "suggestion": "fix\u{7}it",
    });
    let t = finding_text(&meta);
    assert!(t.starts_with("[high] src/a.rs:7 - T"));
    assert!(t.chars().count() <= FINDING_CHARS);
    assert!(t.chars().all(|c| c == '\n' || !c.is_control()));
    let none = finding_text(&json!({"type": "review_finding"}));
    assert!(none.starts_with("[] "));
}

// ------------------------------------------------------------------------------------ deciding

#[test]
fn decide_covers_every_session_state() {
    let run = session(S1, SessionState::Running, Some(1));
    let (i, b) = (idle(), busy());
    let v = |s, a, t, f| verdict(s, a, t, f);
    assert_eq!(v(Some(&run), Some(&i), agent(), false), Verdict::Send);
    assert_eq!(
        v(None, Some(&i), agent(), false),
        Verdict::Blocked(Block::NoSession)
    );

    let ended = session(S1, SessionState::Ended, Some(1));
    assert_eq!(
        v(Some(&ended), Some(&i), agent(), false),
        Verdict::Blocked(Block::Ended)
    );

    let mut elsewhere = run.clone();
    elsewhere.pid = Some(OWN + 1);
    assert_eq!(
        v(Some(&elsewhere), Some(&i), agent(), false),
        Verdict::Blocked(Block::Elsewhere)
    );

    assert_eq!(
        v(Some(&run), Some(&i), None, false),
        Verdict::Blocked(Block::TerminalClosed)
    );
    let dead = Some(TermFacts {
        alive: false,
        agent: true,
        bracketed: true,
        last_user_input: None,
    });
    assert_eq!(
        v(Some(&run), Some(&i), dead, false),
        Verdict::Blocked(Block::TerminalClosed)
    );
    let shell = Some(TermFacts {
        alive: true,
        agent: false,
        bracketed: true,
        last_user_input: None,
    });
    assert_eq!(
        v(Some(&run), Some(&i), shell, true),
        Verdict::Blocked(Block::NotAgent)
    );

    let starting = session(S1, SessionState::Starting, None);
    assert_eq!(
        v(Some(&starting), None, None, false),
        Verdict::Wait(Wait::Starting)
    );
    let starting = session(S1, SessionState::Starting, Some(1));
    assert_eq!(
        v(Some(&starting), Some(&i), agent(), true),
        Verdict::Wait(Wait::Starting)
    );
    assert_eq!(
        v(Some(&run), None, agent(), false),
        Verdict::Wait(Wait::Starting)
    );

    assert_eq!(
        v(Some(&run), Some(&b), agent(), false),
        Verdict::Wait(Wait::MidTurn)
    );
    assert_eq!(v(Some(&run), Some(&b), agent(), true), Verdict::Send);
}

#[test]
fn a_permission_prompt_or_question_is_never_written_to_even_when_forced() {
    let run = session(S1, SessionState::Running, Some(1));
    for force in [false, true] {
        let perm = waiting(WaitKind::Permission, false);
        assert_eq!(
            verdict(Some(&run), Some(&perm), agent(), force),
            Verdict::Wait(Wait::Permission)
        );
        // Permission wins even when the log says idle.
        let perm_idle = waiting(WaitKind::Permission, true);
        assert_eq!(
            verdict(Some(&run), Some(&perm_idle), agent(), force),
            Verdict::Wait(Wait::Permission)
        );
        let question = waiting(WaitKind::Input, false);
        assert_eq!(
            verdict(Some(&run), Some(&question), agent(), force),
            Verdict::Wait(Wait::Question)
        );
    }
    assert!(!Verdict::Wait(Wait::Permission).forceable());
    assert!(!Verdict::Wait(Wait::Question).forceable());
    assert!(Verdict::Wait(Wait::MidTurn).forceable());
    // An idle prompt (agent finished, waiting for the next message) is fine.
    let idle_prompt = waiting(WaitKind::Input, true);
    assert_eq!(
        verdict(Some(&run), Some(&idle_prompt), agent(), false),
        Verdict::Send
    );
}

#[test]
fn a_very_recent_event_and_a_recent_paste_hold_delivery_back() {
    let run = session(S1, SessionState::Running, Some(1));
    let fresh = SessionAttention {
        last_event: Some(ts(110)),
        ..idle()
    };
    assert_eq!(
        verdict(Some(&run), Some(&fresh), agent(), false),
        Verdict::Wait(Wait::Settling)
    );
    assert_eq!(
        verdict(Some(&run), Some(&fresh), agent(), true),
        Verdict::Send
    );
    let i = idle();
    let sent = |sent_at, att: &SessionAttention| {
        decide(&Facts {
            session: Some(&run),
            attention: Some(att),
            term: agent(),
            own_pid: OWN,
            now: ts(110),
            last_sent: Some(sent_at),
            force: true,
        })
    };
    // Sent 5 s ago, the agent has not reacted: wait, even when forced.
    assert_eq!(sent(ts(105), &i), Verdict::Wait(Wait::JustSent));
    // The agent reacted (a later event) and is idle again.
    assert_eq!(sent(ts(95), &i), Verdict::Send);
    // Long ago.
    assert_eq!(sent(ts(50), &i), Verdict::Send);
}

#[test]
fn a_ticket_wide_finding_goes_to_the_tickets_newest_live_session() {
    let mut old = session("0000aaaaaaaa00000001", SessionState::Running, Some(1));
    old.started_at = ts(1);
    let mut new = session("0000aaaaaaaa00000002", SessionState::Running, Some(2));
    new.started_at = ts(2);
    let mut ended = session("0000aaaaaaaa00000003", SessionState::Ended, Some(3));
    ended.started_at = ts(3);
    let mut other = session("0000aaaaaaaa00000004", SessionState::Running, Some(4));
    other.binding = Binding::Ticket("kiln-9".into());
    other.started_at = ts(4);
    let all = [old, new, ended, other];
    let mut d = Delivery {
        id: "c1".into(),
        queued: ts(0),
        workspace: "/w".into(),
        session: None,
        ticket: Some("KILN-3".into()),
        title: String::new(),
        text: String::new(),
        status: DeliveryStatus::Pending,
    };
    assert_eq!(target_session(&d, &all).unwrap().id, "0000aaaaaaaa00000002");
    d.session = Some("0000aaaaaaaa00000003".into());
    assert_eq!(target_session(&d, &all).unwrap().id, "0000aaaaaaaa00000003");
    d.session = Some("missing".into());
    assert!(target_session(&d, &all).is_none());
    d.session = None;
    d.ticket = None;
    assert!(target_session(&d, &all).is_none());
}

// ---------------------------------------------------------------------------------- the store

fn finding(id: &str, title: &str) -> Card {
    let mut c = Card::new(CardKind::Decision, format!("[high] {title}"), "/w");
    c.session = Some(SessionId::parse(S1).unwrap());
    c.ticket = Some("kiln-3".into());
    c.meta = json!({
        "type": "review_finding", "finding": id, "severity": "high", "file": "a.rs",
        "line": 3, "title": title, "detail": format!("detail of {title}"),
        "suggestion": null,
    });
    c
}

fn dirs() -> (tempfile::TempDir, Dirs) {
    let t = tempfile::tempdir().unwrap();
    let d = Dirs::new(t.path().join("config"), t.path().join("data"));
    (t, d)
}

#[test]
fn queuing_is_durable_idempotent_and_only_for_findings() {
    let (_t, dirs) = dirs();
    let store = DeliveryStore::for_dirs(&dirs);
    let card = finding("f1", "Bug");
    let first = store.queue(&card).unwrap();
    let again = store.queue(&card).unwrap();
    assert_eq!(first.id, again.id);
    assert_eq!(store.load().unwrap().len(), 1);
    let d = &store.load().unwrap()[0];
    assert!(d.is_pending());
    assert_eq!(d.session.as_deref(), Some(S1));
    assert!(d.text.starts_with("[high] a.rs:3 - Bug\ndetail of Bug"));
    assert!(store.queue(&Card::new(CardKind::Info, "x", "/w")).is_err());

    store
        .mark_delivered(std::slice::from_ref(&card.id), Some(7))
        .unwrap();
    let d = store.load().unwrap().remove(0);
    assert!(matches!(
        d.status,
        DeliveryStatus::Delivered {
            terminal: Some(7),
            ..
        }
    ));
    // Delivered stays delivered; it cannot be cancelled.
    assert!(store.cancel(&card.id).is_err());
}

#[test]
fn cancel_gives_up_a_pending_delivery() {
    let (_t, dirs) = dirs();
    let store = DeliveryStore::for_dirs(&dirs);
    let card = finding("f1", "Bug");
    store.queue(&card).unwrap();
    let c = store.cancel(&card.id[..10]).unwrap();
    assert!(matches!(c.status, DeliveryStatus::Cancelled { .. }));
    assert!(matches!(
        store.load().unwrap()[0].status,
        DeliveryStatus::Cancelled { .. }
    ));
    assert!(store.cancel(&card.id).is_err());
    assert!(store.cancel("nope").is_err());
}

#[test]
fn loading_skips_bad_lines_other_versions_and_an_unfinished_last_line() {
    let (_t, dirs) = dirs();
    let store = DeliveryStore::for_dirs(&dirs);
    let card = finding("f1", "Bug");
    store.queue(&card).unwrap();
    let mut text = fs::read_to_string(dirs.deliveries_file()).unwrap();
    text.push_str(
        "not json\n{\"v\":99,\"type\":\"queued\",\"id\":\"x\",\"ts\":\"2026-01-01T00:00:00Z\"}\n",
    );
    text.push_str("{\"v\":1,\"type\":\"delivered\",\"id\":\"");
    fs::write(dirs.deliveries_file(), text).unwrap();
    let all = store.load().unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].is_pending());
    assert!(
        DeliveryStore::new(dirs.data_dir().join("none.jsonl"))
            .load()
            .unwrap()
            .is_empty()
    );
}

// ---------------------------------------------------------------------------------- the pump

#[derive(Default)]
struct Fake {
    facts: RefCell<HashMap<u64, TermFacts>>,
    written: RefCell<Vec<(u64, Vec<u8>)>>,
}

impl Terminals for Fake {
    fn facts(&self, terminal: u64, _session: &str) -> Option<TermFacts> {
        self.facts.borrow().get(&terminal).copied()
    }
    fn send(&self, terminal: u64, bytes: &[u8]) -> bool {
        self.written.borrow_mut().push((terminal, bytes.to_vec()));
        true
    }
}

fn fake_with_agent() -> Fake {
    let f = Fake::default();
    f.facts.borrow_mut().insert(1, agent().unwrap());
    f
}

fn pass(
    pump: &mut Pump,
    dirs: &Dirs,
    sessions: &[SessionRecord],
    att: &SessionAttention,
    fake: &Fake,
    now: i64,
    force: Option<&str>,
) -> Report {
    let attention: HashMap<String, SessionAttention> = sessions
        .iter()
        .map(|s| (s.id.clone(), att.clone()))
        .collect();
    pump.run(
        &Env {
            dirs,
            sessions,
            attention: &attention,
            own_pid: OWN,
            now: ts(now),
        },
        fake,
        force,
    )
    .unwrap()
}

#[test]
fn several_accepted_findings_go_out_as_one_paste_exactly_once() {
    let (_t, dirs) = dirs();
    let store = DeliveryStore::for_dirs(&dirs);
    let (a, b) = (finding("f1", "First bug"), finding("f2", "Second bug"));
    store.queue(&a).unwrap();
    store.queue(&b).unwrap();
    let sessions = [session(S1, SessionState::Running, Some(1))];
    let fake = fake_with_agent();
    let mut pump = Pump::default();
    let r = pass(&mut pump, &dirs, &sessions, &idle(), &fake, 110, None);
    assert_eq!(r.sent.len(), 1);
    assert_eq!(r.sent[0].ids, [a.id.clone(), b.id.clone()]);
    let written = fake.written.borrow().clone();
    assert_eq!(written.len(), 1, "one write, nothing interleaved");
    let text = String::from_utf8(written[0].1.clone()).unwrap();
    assert!(text.starts_with("\u{1b}[200~Code review findings"));
    assert!(text.contains("1. [high] a.rs:3 - First bug"));
    assert!(text.contains("2. [high] a.rs:3 - Second bug"));
    assert!(text.ends_with("\u{1b}[201~\r"));
    assert!(
        store
            .load()
            .unwrap()
            .iter()
            .all(|d| matches!(d.status, DeliveryStatus::Delivered { .. }))
    );
    // A second pass (and a fresh pump after a restart) sends nothing.
    let r = pass(&mut pump, &dirs, &sessions, &idle(), &fake, 200, None);
    assert!(r.sent.is_empty() && r.pending.is_empty());
    let r = pass(
        &mut Pump::default(),
        &dirs,
        &sessions,
        &idle(),
        &fake,
        300,
        None,
    );
    assert!(r.sent.is_empty());
    assert_eq!(fake.written.borrow().len(), 1);
}

#[test]
fn a_busy_agent_gets_the_text_when_it_goes_idle_and_force_skips_the_wait() {
    let (_t, dirs) = dirs();
    let store = DeliveryStore::for_dirs(&dirs);
    let card = finding("f1", "Bug");
    store.queue(&card).unwrap();
    let sessions = [session(S1, SessionState::Running, Some(1))];
    let fake = fake_with_agent();
    let mut pump = Pump::default();
    let r = pass(&mut pump, &dirs, &sessions, &busy(), &fake, 110, None);
    assert!(r.sent.is_empty());
    assert_eq!(r.pending[&card.id], Verdict::Wait(Wait::MidTurn));
    assert!(fake.written.borrow().is_empty());
    let r = pass(
        &mut pump,
        &dirs,
        &sessions,
        &busy(),
        &fake,
        111,
        Some(&card.id),
    );
    assert_eq!(r.sent.len(), 1);

    let (_t2, dirs2) = self::dirs();
    DeliveryStore::for_dirs(&dirs2).queue(&card).unwrap();
    let fake2 = fake_with_agent();
    let mut pump2 = Pump::default();
    pass(&mut pump2, &dirs2, &sessions, &busy(), &fake2, 110, None);
    let r = pass(&mut pump2, &dirs2, &sessions, &idle(), &fake2, 120, None);
    assert_eq!(r.sent.len(), 1);
}

type Case = (
    &'static str,
    Vec<SessionRecord>,
    SessionAttention,
    Option<TermFacts>,
    Verdict,
);

#[test]
fn nothing_is_typed_at_a_permission_prompt_a_shell_an_ended_or_closed_session() {
    let card = finding("f1", "Bug");
    let running = session(S1, SessionState::Running, Some(1));
    let cases: Vec<Case> = vec![
        (
            "permission",
            vec![running.clone()],
            waiting(WaitKind::Permission, false),
            agent(),
            Verdict::Wait(Wait::Permission),
        ),
        (
            "shell",
            vec![running.clone()],
            idle(),
            Some(TermFacts {
                alive: true,
                agent: false,
                bracketed: true,
                last_user_input: None,
            }),
            Verdict::Blocked(Block::NotAgent),
        ),
        (
            "ended",
            vec![session(S1, SessionState::Ended, Some(1))],
            idle(),
            agent(),
            Verdict::Blocked(Block::Ended),
        ),
        (
            "closed",
            vec![running.clone()],
            idle(),
            None,
            Verdict::Blocked(Block::TerminalClosed),
        ),
        (
            "unknown session",
            vec![],
            idle(),
            agent(),
            Verdict::Blocked(Block::NoSession),
        ),
    ];
    for (name, sessions, att, term, want) in cases {
        let (_t, dirs) = dirs();
        let store = DeliveryStore::for_dirs(&dirs);
        store.queue(&card).unwrap();
        let fake = Fake::default();
        if let Some(t) = term {
            fake.facts.borrow_mut().insert(1, t);
        }
        let mut pump = Pump::default();
        // Even forced.
        let r = pass(
            &mut pump,
            &dirs,
            &sessions,
            &att,
            &fake,
            110,
            Some(&card.id),
        );
        assert!(r.sent.is_empty(), "{name}");
        assert_eq!(r.pending[&card.id], want, "{name}");
        assert!(
            fake.written.borrow().is_empty(),
            "{name}: wrote to the terminal"
        );
        assert!(
            store.load().unwrap()[0].is_pending(),
            "{name}: still pending, visibly"
        );
    }
}

#[test]
fn a_pending_delivery_is_sent_once_the_prompt_is_answered() {
    let (_t, dirs) = dirs();
    let store = DeliveryStore::for_dirs(&dirs);
    let card = finding("f1", "Bug");
    store.queue(&card).unwrap();
    let sessions = [session(S1, SessionState::Running, Some(1))];
    let fake = fake_with_agent();
    let mut pump = Pump::default();
    pass(
        &mut pump,
        &dirs,
        &sessions,
        &waiting(WaitKind::Permission, false),
        &fake,
        110,
        None,
    );
    assert!(fake.written.borrow().is_empty());
    let r = pass(&mut pump, &dirs, &sessions, &idle(), &fake, 120, None);
    assert_eq!(r.sent.len(), 1);
}

#[test]
fn text_without_bracketed_paste_is_one_line() {
    let (_t, dirs) = dirs();
    DeliveryStore::for_dirs(&dirs)
        .queue(&finding("f1", "Bug"))
        .unwrap();
    let sessions = [session(S1, SessionState::Running, Some(1))];
    let fake = Fake::default();
    fake.facts.borrow_mut().insert(
        1,
        TermFacts {
            alive: true,
            agent: true,
            bracketed: false,
            last_user_input: None,
        },
    );
    pass(
        &mut Pump::default(),
        &dirs,
        &sessions,
        &idle(),
        &fake,
        110,
        None,
    );
    let w = fake.written.borrow()[0].1.clone();
    assert!(!w.contains(&b'\n') && !w.contains(&0x1b));
    assert_eq!(w.iter().filter(|b| **b == b'\r').count(), 1);
}

#[test]
fn a_long_queue_is_split_into_pastes_of_bounded_size() {
    let (_t, dirs) = dirs();
    let store = DeliveryStore::for_dirs(&dirs);
    for n in 0..12 {
        let mut c = finding(&format!("f{n}"), &format!("Bug {n}"));
        c.meta["detail"] = json!("x".repeat(900));
        store.queue(&c).unwrap();
    }
    let sessions = [session(S1, SessionState::Running, Some(1))];
    let fake = fake_with_agent();
    let mut pump = Pump::default();
    let r = pass(&mut pump, &dirs, &sessions, &idle(), &fake, 110, None);
    assert!(r.sent[0].ids.len() < 12 && !r.sent[0].ids.is_empty());
    assert_eq!(r.pending.len(), 12 - r.sent[0].ids.len());
    assert!(fake.written.borrow()[0].1.len() <= BATCH_CHARS + 400);
    // The rest follows after the agent reacted and went idle again.
    let att = SessionAttention {
        last_event: Some(ts(200)),
        ..idle()
    };
    let r2 = pass(&mut pump, &dirs, &sessions, &att, &fake, 205, None);
    assert!(!r2.sent.is_empty());
}

// ------------------------------------------------------- open tool calls and typed drafts

fn with_open(n: usize) -> SessionAttention {
    SessionAttention {
        open_tools: n,
        ..busy()
    }
}

fn typed_at(sec: i64) -> Option<TermFacts> {
    Some(TermFacts {
        last_user_input: Some(ts(sec)),
        ..agent().unwrap()
    })
}

#[test]
fn an_open_tool_call_may_be_a_permission_prompt_not_yet_announced() {
    let run = session(S1, SessionState::Running, Some(1));
    let open = with_open(1);
    for force in [false, true] {
        assert_eq!(
            verdict(Some(&run), Some(&open), agent(), force),
            Verdict::Wait(Wait::ToolOpen),
            "force {force}"
        );
    }
    assert!(!Verdict::Wait(Wait::ToolOpen).forceable());
    // No open call: plain mid-turn, which Send now may override.
    assert_eq!(
        verdict(Some(&run), Some(&busy()), agent(), true),
        Verdict::Send
    );
}

#[test]
fn typed_text_since_the_last_prompt_is_a_draft_that_send_now_may_follow() {
    let run = session(S1, SessionState::Running, Some(1));
    let idle_att = idle();
    // Typed, agent never prompted.
    assert_eq!(
        verdict(Some(&run), Some(&idle_att), typed_at(105), false),
        Verdict::Wait(Wait::Draft)
    );
    assert_eq!(
        verdict(Some(&run), Some(&idle_att), typed_at(105), true),
        Verdict::Send
    );
    // The prompt came after the typing: the draft was sent.
    let after = SessionAttention {
        last_prompt: Some(ts(106)),
        ..idle()
    };
    assert_eq!(
        verdict(Some(&run), Some(&after), typed_at(105), false),
        Verdict::Send
    );
    // Typed after the prompt.
    let before = SessionAttention {
        last_prompt: Some(ts(104)),
        ..idle()
    };
    assert_eq!(
        verdict(Some(&run), Some(&before), typed_at(105), false),
        Verdict::Wait(Wait::Draft)
    );
    // Never typed: sends.
    assert_eq!(
        verdict(Some(&run), Some(&idle_att), agent(), false),
        Verdict::Send
    );
    assert!(Verdict::Wait(Wait::Draft).forceable());
    assert_eq!(
        Verdict::Wait(Wait::Draft).send_now_label(),
        "Send after my text"
    );
    assert_eq!(Verdict::Wait(Wait::MidTurn).send_now_label(), "Send now");
    assert!(Verdict::Wait(Wait::Draft).label().contains("unsent text"));
}

#[test]
fn precedence_runs_from_what_is_wrong_to_what_is_only_early() {
    let run = session(S1, SessionState::Running, Some(1));
    let at = |att: SessionAttention, t, force| verdict(Some(&run), Some(&att), t, force);
    let typed = typed_at(105);
    // Permission beats an open call, a draft and mid-turn.
    let perm = SessionAttention {
        waiting: Some(Waiting {
            kind: WaitKind::Permission,
            message: String::new(),
            since: ts(100),
        }),
        ..with_open(2)
    };
    assert_eq!(at(perm, typed, true), Verdict::Wait(Wait::Permission));
    // A question beats an open call.
    let question = SessionAttention {
        waiting: Some(Waiting {
            kind: WaitKind::Input,
            message: String::new(),
            since: ts(100),
        }),
        ..with_open(1)
    };
    assert_eq!(at(question, typed, true), Verdict::Wait(Wait::Question));
    // An open call beats mid-turn, a draft and a recent paste.
    assert_eq!(
        at(with_open(3), typed, false),
        Verdict::Wait(Wait::ToolOpen)
    );
    // Mid-turn beats a draft; a draft beats settling.
    assert_eq!(at(busy(), typed, false), Verdict::Wait(Wait::MidTurn));
    let fresh = SessionAttention {
        last_event: Some(ts(110)),
        ..idle()
    };
    assert_eq!(at(fresh.clone(), typed, false), Verdict::Wait(Wait::Draft));
    assert_eq!(at(fresh, agent(), false), Verdict::Wait(Wait::Settling));
    // A shell, an ended Session and a closed terminal beat all of it.
    let shell = Some(TermFacts {
        agent: false,
        ..typed.unwrap()
    });
    assert_eq!(
        at(with_open(1), shell, true),
        Verdict::Blocked(Block::NotAgent)
    );
    let ended = session(S1, SessionState::Ended, Some(1));
    assert_eq!(
        verdict(Some(&ended), Some(&with_open(1)), typed, true),
        Verdict::Blocked(Block::Ended)
    );
}

#[test]
fn the_pump_holds_a_draft_and_sends_it_after_the_users_text_on_request() {
    let (_t, dirs) = dirs();
    let card = finding("f1", "Bug");
    DeliveryStore::for_dirs(&dirs).queue(&card).unwrap();
    let sessions = [session(S1, SessionState::Running, Some(1))];
    let fake = fake_with_agent();
    fake.facts.borrow_mut().get_mut(&1).unwrap().last_user_input = Some(ts(105));
    let mut pump = Pump::default();
    let r = pass(&mut pump, &dirs, &sessions, &idle(), &fake, 110, None);
    assert!(r.sent.is_empty() && fake.written.borrow().is_empty());
    assert_eq!(r.pending[&card.id], Verdict::Wait(Wait::Draft));
    let r = pass(
        &mut pump,
        &dirs,
        &sessions,
        &idle(),
        &fake,
        111,
        Some(&card.id),
    );
    assert_eq!(r.sent.len(), 1);
}

#[test]
fn an_open_call_in_the_pump_is_never_written_to_even_forced() {
    let (_t, dirs) = dirs();
    let card = finding("f1", "Bug");
    DeliveryStore::for_dirs(&dirs).queue(&card).unwrap();
    let sessions = [session(S1, SessionState::Running, Some(1))];
    let fake = fake_with_agent();
    let r = pass(
        &mut Pump::default(),
        &dirs,
        &sessions,
        &with_open(1),
        &fake,
        110,
        Some(&card.id),
    );
    assert!(fake.written.borrow().is_empty());
    assert_eq!(r.pending[&card.id], Verdict::Wait(Wait::ToolOpen));
}
