//! `agent-ready` and `repo` through the `kiln` binary (ADR-0020).

#![allow(clippy::unwrap_used)]

use std::fs;
use std::process::{Command, Output};

use kiln_core::cards::{Card, CardStore};
use kiln_core::ticket::{Ticket, is_agent_ready};
use kiln_core::{Dirs, Workspace};
use serde_json::Value;

const SESSION: &str = "0000aaaaaaaa00000001";

struct Env {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    Env { tmp, ws, dirs }
}

impl Env {
    fn run(&self, session: Option<&str>, args: &[&str]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_kiln"));
        c.current_dir(self.tmp.path())
            .env("KILN_CONFIG_DIR", self.tmp.path().join("config"))
            .env("KILN_DATA_DIR", self.tmp.path().join("data"))
            .env("KILN_WORKSPACE", self.ws.root())
            .env_remove("KILN_SESSION")
            .args(args);
        if let Some(s) = session {
            c.env("KILN_SESSION", s);
        }
        c.output().unwrap()
    }

    fn ok(&self, session: Option<&str>, args: &[&str]) -> String {
        let out = self.run(session, args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {err}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn ticket(&self, id: &str) -> Ticket {
        Ticket::read(&self.ws.tickets_dir().join(format!("{id}.md"))).unwrap()
    }

    fn ready(&self, id: &str) -> bool {
        is_agent_ready(&self.dirs, &self.ws, &self.ticket(id))
    }

    fn cards(&self) -> Vec<Card> {
        CardStore::new(self.dirs.cards_file()).load().unwrap().cards
    }
}

#[test]
fn the_user_may_set_the_label() {
    let e = env();
    e.ok(None, &["create", "one", "--label", "agent-ready"]);
    assert!(e.ready("kiln-1"));
    e.ok(None, &["update", "kiln-1", "--remove-label", "agent-ready"]);
    assert!(!e.ready("kiln-1"));
    e.ok(None, &["update", "kiln-1", "--add-label", "agent-ready"]);
    assert!(e.ready("kiln-1"));
    assert!(e.cards().is_empty());
}

#[test]
fn a_session_gets_a_card_instead_of_the_label() {
    let e = env();
    e.ok(Some(SESSION), &["create", "one", "--label", "Agent-Ready"]);
    e.ok(None, &["create", "two"]);
    e.ok(
        Some(SESSION),
        &["update", "kiln-2", "--add-label", "agent-ready"],
    );
    e.ok(
        Some(SESSION),
        &["update", "kiln-2", "--add-label", "agent-ready"],
    );
    for id in ["kiln-1", "kiln-2"] {
        assert!(e.ticket(id).labels.is_empty(), "{id}");
        assert!(!e.ready(id));
    }
    let cards = e.cards();
    let titles: Vec<&str> = cards.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Let a Ghost work on kiln-1?", "Let a Ghost work on kiln-2?"]
    );

    let own = e.run(Some(SESSION), &["cards", "resolve", &cards[1].id, "yes"]);
    assert!(!own.status.success(), "an agent cannot say yes");
    assert!(!e.ready("kiln-2"));
    e.ok(None, &["cards", "resolve", &cards[1].id, "yes"]);
    assert!(e.ready("kiln-2"));
    assert_eq!(e.ticket("kiln-2").labels, ["agent-ready"]);
}

#[test]
fn a_label_written_into_the_file_allows_nothing() {
    let e = env();
    e.ok(None, &["create", "one"]);
    let path = e.ws.tickets_dir().join("kiln-1.md");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("labels: []", "labels: [agent-ready]")).unwrap();
    assert!(!e.ready("kiln-1"));
    e.ok(Some(SESSION), &["update", "kiln-1", "--title", "other"]);
    e.ok(None, &["comment", "kiln-1", "seen"]);
    assert!(!e.ready("kiln-1"));
    assert!(
        e.ok(None, &["show", "kiln-1"])
            .contains("not allowed by you")
    );
    e.ok(
        Some(SESSION),
        &["update", "kiln-1", "--add-label", "agent-ready"],
    );
    assert!(!e.ready("kiln-1"));
    assert_eq!(e.cards().len(), 1);
}

fn open_cards(e: &Env, id: &str) -> usize {
    e.cards()
        .iter()
        .filter(|c| c.meta["type"] == "agent_ready" && c.ticket.as_deref() == Some(id))
        .filter(|c| c.resolved.is_none())
        .count()
}

#[test]
fn an_agent_moving_a_ticket_in_raises_one_card() {
    let e = env();
    e.ok(None, &["create", "one", "--label", "agent-ready"]);
    e.ok(None, &["create", "two"]);
    let into = ["update", "kiln-2", "--parent", "kiln-1"];
    e.ok(Some(SESSION), &into);
    e.ok(Some(SESSION), &into);
    assert_eq!(open_cards(&e, "kiln-2"), 1);
    assert!(!e.ready("kiln-2"));
    assert!(e.ticket("kiln-2").labels.is_empty());
    e.ok(None, &["update", "kiln-2", "--title", "other"]);
    e.ok(None, &into);
    assert!(!e.ready("kiln-2"), "the parent did not change");
}

#[test]
fn the_user_moving_a_ticket_in_covers_it_at_once() {
    let e = env();
    e.ok(None, &["create", "one", "--label", "agent-ready"]);
    e.ok(None, &["create", "two"]);
    let labels = e.ticket("kiln-2").labels;
    e.ok(None, &["update", "kiln-2", "--parent", "kiln-1"]);
    assert!(e.ready("kiln-2"));
    assert_eq!(e.ticket("kiln-2").labels, labels);
    assert!(e.cards().is_empty());
    let shown = e.ok(None, &["show", "kiln-2"]);
    assert!(shown.contains("allowed by kiln-1"), "{shown}");
    let json: Value = serde_json::from_str(&e.ok(None, &["show", "kiln-2", "--json"])).unwrap();
    assert_eq!(json["allowed_by"], "kiln-1");
    assert_eq!(json["agent_ready"], true);
    assert!(e.ok(None, &["show", "kiln-1"]).contains("ghost:    yes"));
}

#[test]
fn a_ticket_moved_out_and_back_by_an_agent_asks_again() {
    for leaves in [None, Some(SESSION)] {
        let e = env();
        e.ok(None, &["create", "one", "--label", "agent-ready"]);
        e.ok(None, &["create", "two"]);
        e.ok(None, &["update", "kiln-2", "--parent", "kiln-1"]);
        e.ok(Some(SESSION), &["create", "below", "--parent", "kiln-2"]);
        assert!(e.ready("kiln-2.1"));
        e.ok(leaves, &["update", "kiln-2", "--parent", "none"]);
        e.ok(Some(SESSION), &["update", "kiln-2", "--parent", "kiln-1"]);
        assert!(!e.ready("kiln-2"));
        assert!(!e.ready("kiln-2.1"));
        assert_eq!(open_cards(&e, "kiln-2"), 1);
    }
}

fn with_a_moved_in_ticket() -> Env {
    let e = env();
    e.ok(None, &["create", "one", "--label", "agent-ready"]);
    e.ok(None, &["create", "two"]);
    e.ok(Some(SESSION), &["create", "below", "--parent", "kiln-2"]);
    e
}

fn asks(e: &Env, id: &str) {
    assert!(!e.ready(id), "{id} must not start");
    assert_eq!(open_cards(e, id), 1, "{id}");
}

#[test]
fn a_ticket_that_left_below_a_moved_in_one_asks_when_an_agent_moves_it_back() {
    let e = with_a_moved_in_ticket();
    e.ok(None, &["update", "kiln-2", "--parent", "kiln-1"]);
    e.ok(None, &["update", "kiln-2.1", "--parent", "none"]);
    assert!(!e.ready("kiln-2.1"));
    e.ok(Some(SESSION), &["update", "kiln-2.1", "--parent", "kiln-2"]);
    asks(&e, "kiln-2.1");
    e.ok(None, &["update", "kiln-2.1", "--parent", "none"]);
    e.ok(None, &["update", "kiln-2.1", "--parent", "kiln-2"]);
    assert!(e.ready("kiln-2.1"), "the user's own move");
}

#[test]
fn a_ticket_made_later_that_an_agent_moves_out_and_back_asks() {
    let e = with_a_moved_in_ticket();
    e.ok(None, &["update", "kiln-2", "--parent", "kiln-1"]);
    e.ok(Some(SESSION), &["create", "later", "--parent", "kiln-2"]);
    assert!(e.ready("kiln-2.2"), "newly made below");
    e.ok(Some(SESSION), &["update", "kiln-2.2", "--parent", "none"]);
    e.ok(Some(SESSION), &["update", "kiln-2.2", "--parent", "kiln-2"]);
    asks(&e, "kiln-2.2");
}

#[test]
fn a_ticket_outside_when_the_user_moved_its_parent_in_asks() {
    for out in ["none", "kiln-1"] {
        let e = with_a_moved_in_ticket();
        e.ok(Some(SESSION), &["update", "kiln-2.1", "--parent", out]);
        e.ok(None, &["update", "kiln-2", "--parent", "kiln-1"]);
        e.ok(Some(SESSION), &["update", "kiln-2.1", "--parent", "kiln-2"]);
        asks(&e, "kiln-2.1");
        e.ok(Some(SESSION), &["create", "new", "--parent", "kiln-2"]);
        assert!(e.ready("kiln-2.2"), "newly made below");
    }
}

#[test]
fn a_ticket_an_agent_takes_from_under_a_switched_off_one_asks() {
    for own_yes in [true, false] {
        let e = env();
        e.ok(None, &["create", "one", "--label", "agent-ready"]);
        e.ok(None, &["create", "two", "--parent", "kiln-1"]);
        e.ok(None, &["create", "three", "--parent", "kiln-1"]);
        if own_yes {
            e.ok(None, &["update", "kiln-1.2", "--add-label", "agent-ready"]);
        }
        let off = e.ticket("kiln-1.1");
        kiln_core::ticket::switch_agent_ready(&e.dirs, &e.ws, &off, false).unwrap();
        e.ok(None, &["update", "kiln-1.2", "--parent", "kiln-1.1"]);
        assert!(!e.ready("kiln-1.2"));
        e.ok(Some(SESSION), &["update", "kiln-1.2", "--parent", "kiln-1"]);
        asks(&e, "kiln-1.2");
        e.ok(None, &["update", "kiln-1.2", "--parent", "kiln-1.1"]);
        e.ok(None, &["update", "kiln-1.2", "--parent", "kiln-1"]);
        assert!(e.ready("kiln-1.2"), "the user's own move");
    }
}

#[test]
fn show_names_the_repo_and_the_parent_it_came_from() {
    let e = env();
    e.ok(None, &["create", "top"]);
    e.ok(None, &["create", "middle", "--parent", "kiln-1"]);
    e.ok(None, &["create", "leaf", "--parent", "kiln-1.1"]);
    let json =
        |id: &str| -> Value { serde_json::from_str(&e.ok(None, &["show", id, "--json"])).unwrap() };
    assert_eq!(json("kiln-1.1.1")["repo"], Value::Null);
    let path = e.ws.tickets_dir().join("kiln-1.md");
    let mut top = e.ticket("kiln-1");
    top.repo = Some("unheard-of".into());
    top.save(&path).unwrap();
    let leaf = json("kiln-1.1.1");
    assert_eq!(leaf["repo"], "unheard-of");
    assert_eq!(leaf["repo_from"], "kiln-1");
    assert_eq!(leaf["repo_path"], Value::Null);
    let shown = e.ok(None, &["show", "kiln-1.1.1"]);
    assert!(
        shown.contains("unheard-of (from kiln-1)") && shown.contains("no repository named"),
        "{shown}"
    );

    let folder = e.tmp.path().join("a folder");
    let mut middle = e.ticket("kiln-1.1");
    middle.repo = Some(folder.to_string_lossy().into_owned());
    middle
        .save(&e.ws.tickets_dir().join("kiln-1.1.md"))
        .unwrap();
    let leaf = json("kiln-1.1.1");
    assert_eq!(leaf["repo_from"], "kiln-1.1", "the nearest parent's");
    assert_eq!(leaf["repo_path"], folder.to_string_lossy().as_ref());
}
