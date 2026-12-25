#![allow(clippy::unwrap_used)]

use std::fs;

use serde_json::json;

use super::*;
use crate::cards::{CardOption, Resolution};
use crate::session::{Binding, SessionId};
use crate::ticket::TicketId;
use crate::workspace::Workspace;

fn at(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + secs).unwrap()
}

fn ticket(id: &str, labels: &[&str]) -> Ticket {
    let mut t = Ticket::new(TicketId::parse(id).unwrap(), format!("Title of {id}"));
    t.created = at(-10_000);
    t.updated = at(-10_000);
    t.labels = labels.iter().map(|l| (*l).to_owned()).collect();
    t
}

fn record(id: &str, ticket: Option<&str>, ended: Option<i64>, exit: Option<u32>) -> SessionRecord {
    SessionRecord {
        id: id.into(),
        state: if ended.is_some() {
            SessionState::Ended
        } else {
            SessionState::Running
        },
        binding: ticket.map_or(Binding::Scratch, |t| Binding::Ticket(t.into())),
        workspace: "/w".into(),
        cwd: "/w".into(),
        agent: "claude".into(),
        branch: None,
        terminal: None,
        pid: None,
        started_at: at(1),
        last_event_at: Some(at(2)),
        ended_at: ended.map(at),
        end_reason: ended.map(|_| "other".into()),
        exit_code: exit,
        agent_session: None,
        events: 1,
        subagent_events: 0,
        prompts: 1,
        tools: 0,
        skipped_lines: 0,
        account: None,
    }
}

fn session(record: SessionRecord, paths: &[&str]) -> SessionInput {
    SessionInput {
        record,
        files: paths
            .iter()
            .map(|p| FileChange {
                path: (*p).into(),
                old_path: None,
                status: 'M',
                added: Some(2),
                removed: Some(1),
            })
            .collect(),
    }
}

fn card(id: &str, kind: CardKind, created: i64, ticket: Option<&str>) -> Card {
    let mut c = Card::new(kind, format!("card {id}"), "/w");
    c.id = id.into();
    c.created = at(created);
    c.ticket = ticket.map(str::to_owned);
    c
}

fn resolved(mut c: Card, when: i64) -> Card {
    c.options = vec![CardOption {
        key: "keep".into(),
        label: "Keep it".into(),
        ..Default::default()
    }];
    c.resolved = Some(Resolution {
        option_key: "keep".into(),
        at: at(when),
        text: None,
    });
    c
}

fn facts(b: &Brief) -> Vec<&Fact> {
    b.themes.iter().flat_map(|t| &t.facts).collect()
}

#[test]
fn only_what_is_new_and_open_decisions_of_any_age() {
    let inputs = Inputs {
        cards: vec![
            card("old-open", CardKind::Decision, -50, None),
            resolved(card("old-done", CardKind::Decision, -50, None), -20),
            resolved(card("now-done", CardKind::Decision, -50, None), 5),
            card("old-info", CardKind::Info, -50, None),
            resolved(card("seen-info", CardKind::Info, 5, None), 6),
            card("new-info", CardKind::Info, 0, None),
        ],
        sessions: vec![
            session(record("s-old", None, Some(-1), Some(1)), &[]),
            session(record("s-new", None, Some(3), Some(0)), &[]),
        ],
        tickets: vec![ticket("kiln-1", &[])],
    };
    let b = compose(&inputs, at(0), false);
    let got: Vec<(FactKind, bool)> = facts(&b).iter().map(|f| (f.kind, f.new)).collect();
    assert_eq!(
        got,
        [
            (FactKind::DecisionOpen, false),
            (FactKind::SessionFinished, true),
            (FactKind::DecisionResolved, true),
            (FactKind::InfoCard, true),
        ]
    );
    assert_eq!(facts(&b)[2].title, "card now-done (decided: Keep it)");
}

#[test]
fn failures_are_recognised() {
    let mut stale = record("s-stale", None, Some(3), None);
    stale.end_reason = Some("stale".into());
    let mut review = card("r", CardKind::Info, 4, None);
    review.meta = json!({"type": INFO_META, "outcome": "timeout"});
    let mut clean = card("c", CardKind::Info, 4, None);
    clean.meta = json!({"type": INFO_META, "outcome": "no_findings"});
    let inputs = Inputs {
        cards: vec![review, clean],
        sessions: vec![
            session(stale, &[]),
            session(record("s-exit", None, Some(5), Some(2)), &[]),
            session(record("s-live", None, None, None), &[]),
        ],
        tickets: vec![],
    };
    let b = compose(&inputs, at(0), false);
    assert_eq!(b.count(Category::Failure), 3);
    assert_eq!(b.count(Category::Info), 2);
    assert!(facts(&b)[0].title.contains("failed (exit 2)"));
}

/// At `assert_eq!`: The decision leads, then finished work, then plain news (newest first).
///
/// At `let mut shuffled = inputs.clone();`: The same inputs in another order give the same brief.
#[test]
fn themes_by_label_area_family_and_urgency() {
    let mut child = ticket("kiln-5.1", &[]);
    child.created = at(1);
    let mut closed = ticket("kiln-2", &["ui", "zeta"]);
    closed.state = State::Done;
    closed.closed = Some(at(9));
    closed.close_reason = Some("shipped".into());
    let mut finding = card("f", CardKind::Decision, 2, Some("kiln-3"));
    finding.meta = json!({"type": "review_finding", "file": "crates\\core\\src\\a.rs"});
    let mut commented = ticket("kiln-4", &["ui"]);
    commented.add_comment(at(-5), "kyle", "old").unwrap();
    commented.add_comment(at(4), "agent", "new").unwrap();
    let inputs = Inputs {
        cards: vec![finding, card("bare", CardKind::Info, 1, None)],
        sessions: vec![session(
            record("s1", Some("kiln-3"), Some(8), Some(0)),
            &["crates/core/src/b.rs", "docs/x.md", "README.md"],
        )],
        tickets: vec![
            child,
            ticket("kiln-5", &[]),
            closed,
            ticket("kiln-3", &[]),
            commented,
        ],
    };
    let b = compose(&inputs, at(0), false);
    let names: Vec<(ThemeKind, &str)> =
        b.themes.iter().map(|t| (t.kind, t.name.as_str())).collect();
    assert_eq!(
        names,
        [
            (ThemeKind::Area, "crates/core"),
            (ThemeKind::Label, "ui"),
            (ThemeKind::Family, "Title of kiln-5"),
            (ThemeKind::Other, "other"),
        ]
    );
    assert_eq!(b.themes[0].tickets, ["kiln-3"]);
    let finished = &b.themes[0].facts[1];
    assert_eq!((finished.added, finished.removed), (6, 3));
    assert_eq!(b.themes[1].tickets, ["kiln-2", "kiln-4"]);
    assert_eq!(b.themes[1].facts[1].detail.as_deref(), Some("agent: new"));

    let mut shuffled = inputs.clone();
    shuffled.cards.reverse();
    shuffled.tickets.reverse();
    assert_eq!(compose(&shuffled, at(0), false), b);
}

#[test]
fn a_session_fact_carries_the_result_card_text() {
    let mut result_card = card("res", CardKind::Info, 4, Some("kiln-1"));
    result_card.meta = json!({"type": result::META_TYPE, "has_text": true});
    result_card.session = SessionId::parse("s1").ok();
    result_card.body_md = "All done.".into();
    let inputs = Inputs {
        cards: vec![result_card],
        sessions: vec![session(record("s1", Some("kiln-1"), Some(3), None), &[])],
        tickets: vec![],
    };
    let b = compose(&inputs, at(0), false);
    assert_eq!(facts(&b).len(), 1);
    assert_eq!(facts(&b)[0].detail.as_deref(), Some("All done."));
}

#[test]
fn the_viewed_mark_is_per_workspace_and_never_moves_back() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::init(tmp.path().join("a"), "kiln").unwrap();
    let other = Workspace::init(tmp.path().join("b"), "kiln").unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    assert_eq!(last_viewed(&dirs, &ws), None);
    let fraction = at(100) + Duration::milliseconds(700);
    assert_eq!(mark_viewed(&dirs, &ws, fraction).unwrap(), at(100));
    mark_viewed(&dirs, &other, at(5)).unwrap();
    assert_eq!(mark_viewed(&dirs, &ws, at(50)).unwrap(), at(100));
    assert_eq!(last_viewed(&dirs, &ws), Some(at(100)));
    assert_eq!(last_viewed(&dirs, &other), Some(at(5)));

    let newer = r#"{"v":2,"workspaces":{}}"#;
    fs::write(dirs.catchup_file(), newer).unwrap();
    assert_eq!(last_viewed(&dirs, &ws), None);
    assert!(mark_viewed(&dirs, &ws, at(200)).is_err());
    assert_eq!(fs::read_to_string(dirs.catchup_file()).unwrap(), newer);

    fs::write(dirs.catchup_file(), "garbage").unwrap();
    assert_eq!(mark_viewed(&dirs, &ws, at(200)).unwrap(), at(200));
}

fn labelled_brief(labels: usize) -> Brief {
    let tickets: Vec<Ticket> = (1..=labels)
        .map(|n| {
            let mut t = ticket(&format!("kiln-{n}"), &[&format!("l{n:02}")]);
            t.created = at(n as i64);
            t
        })
        .collect();
    let inputs = Inputs {
        tickets,
        ..Inputs::default()
    };
    compose(&inputs, at(0), false)
}

#[test]
fn cards_are_capped_and_still_cover_every_fact() {
    assert_eq!(labelled_brief(MAX_CARDS).cards().len(), MAX_CARDS);
    let brief = labelled_brief(MAX_CARDS + 3);
    let cards = brief.cards();
    assert_eq!(cards.len(), MAX_CARDS);
    assert_eq!(cards[MAX_CARDS - 1].title, "Everything else");
    assert_eq!(cards[MAX_CARDS - 1].facts.len(), 4);
    assert_eq!(cards.iter().map(|c| c.facts.len()).sum::<usize>(), 10);
}

#[test]
fn a_summary_reply_is_read_by_card_number() {
    let reply = "Sure:\n```json\n{\"cards\":[{\"n\":2,\"summary\":\" Two. \"},{\"n\":9,\"summary\":\"x\"}]}\n```";
    assert_eq!(
        summary::parse_reply(reply, 2),
        Some(vec![None, Some("Two.".to_owned())])
    );
    assert_eq!(summary::parse_reply("no json", 2), None);
    assert_eq!(summary::parse_reply("{\"cards\":[]}", 2), None);
}

#[test]
fn the_summary_command_gets_no_tools_and_can_be_turned_off() {
    let mut s = crate::Settings::default();
    let (program, args) = summary::command(&s).unwrap();
    assert_eq!(program, "claude");
    let tools = args.iter().position(|a| a == "--tools").unwrap();
    assert_eq!(args[tools + 1], "");
    s.agent_command = "my-agent --x".into();
    assert_eq!(summary::command(&s).unwrap().0, "claude");
    s.summary_command = Some("llm -m \"a b\"".into());
    assert_eq!(
        summary::command(&s),
        Some(("llm".into(), vec!["-m".into(), "a b".into()]))
    );
    s.summary_command = Some("off".into());
    assert_eq!(summary::command(&s), None);
}

#[test]
fn a_summary_runs_the_command_and_a_failing_one_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = crate::Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let cards = labelled_brief(1).cards();
    let reply = r#"{"cards":[{"n":1,"summary":"ok"}]}"#;
    let file = tmp.path().join("reply.json");
    fs::write(&file, reply).unwrap();
    let mut s = crate::Settings {
        summary_command: Some(if cfg!(windows) {
            format!("cmd.exe /c type \"{}\"", file.display())
        } else {
            format!("cat \"{}\"", file.display())
        }),
        ..crate::Settings::default()
    };
    let got = summary::summarize(&s, &dirs, &cards, summary::Variant::SinceViewed).unwrap();
    assert_eq!(got, vec![Some("ok".to_owned())]);
    s.summary_command = Some("definitely-not-a-program-kiln".into());
    assert!(summary::summarize(&s, &dirs, &cards, summary::Variant::EndOfDay).is_err());
}

#[test]
fn a_session_closed_by_hand_is_not_a_failure() {
    let mut r = record("s1", None, Some(5), None);
    r.end_reason = Some("terminal closed".into());
    let inputs = Inputs {
        sessions: vec![session(r, &[])],
        ..Inputs::default()
    };
    let brief = compose(&inputs, at(0), false);
    assert_eq!(brief.count(Category::Failure), 0);
    assert_eq!(brief.count(Category::Done), 1);
}
