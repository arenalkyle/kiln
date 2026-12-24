#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

use kiln_core::cards::{Card, CardKind, CardStore};
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::{Dirs, Workspace};
use time::OffsetDateTime;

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

fn kiln(e: &Env, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(args)
        .arg("--workspace")
        .arg(e.ws.root())
        .env("KILN_CONFIG_DIR", e.tmp.path().join("config"))
        .env("KILN_DATA_DIR", e.tmp.path().join("data"))
        .output()
        .unwrap()
}

fn json(o: &Output) -> serde_json::Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn catchup_reads_and_marks_viewed_only_when_asked() {
    let e = env();
    let created = kiln(&e, &["create", "Fix the thing", "--label", "core"]);
    assert!(created.status.success());

    let id = "0000aaaaaaaa00000001";
    let log = e.dirs.events_dir().join(format!("{id}.jsonl"));
    let ts = OffsetDateTime::now_utc() - time::Duration::hours(1);
    for event in [
        KilnEvent::SessionStarted {
            binding: Binding::Ticket("kiln-1".into()),
            workspace: workspace_key_of(&e.ws),
            cwd: e.ws.root().display().to_string(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        },
        KilnEvent::TerminalExited { code: Some(3) },
    ] {
        append_line(&log, &kiln_line(id, ts, &event)).unwrap();
    }
    let mut card = Card::new(CardKind::Decision, "Which way?", workspace_key_of(&e.ws));
    card.created = ts;
    CardStore::new(e.dirs.cards_file())
        .append_created(&card)
        .unwrap();

    let brief = json(&kiln(&e, &["catchup", "--json"]));
    assert_eq!(brief["first_view"], true);
    assert_eq!(brief["counts"]["decision"], 1);
    assert_eq!(brief["counts"]["failure"], 1);
    assert_eq!(brief["themes"][0]["facts"][0]["kind"], "decision_open");
    assert_eq!(brief["themes"][1]["name"], "core");
    assert_eq!(brief["themes"][1]["facts"][0]["kind"], "session_failed");
    assert!(!e.dirs.catchup_file().exists(), "a read marks nothing");

    json(&kiln(&e, &["catchup", "--json", "--mark-viewed"]));
    let after = json(&kiln(&e, &["catchup", "--json"]));
    assert_eq!(after["first_view"], false);
    assert_eq!(after["counts"]["failure"], 0);
    assert_eq!(after["counts"]["decision"], 1);

    let since = ["catchup", "--json", "--since", "2000-01-01T00:00:00Z"];
    let all = json(&kiln(&e, &since));
    assert_eq!(all["counts"]["failure"], 1);
    let bad = kiln(&e, &["catchup", "--since", "yesterday"]);
    assert!(!bad.status.success());
}

/// At `let settings = kiln_core::Settings`: No agent is run in tests: the command does not exist.
#[test]
fn summarize_adds_cards_and_a_failed_summary_keeps_the_facts() {
    let e = env();
    assert!(kiln(&e, &["create", "Fix the thing"]).status.success());
    let settings = kiln_core::Settings {
        summary_command: Some("definitely-not-a-program-kiln".into()),
        ..kiln_core::Settings::default()
    };
    settings.save_to(&e.dirs).unwrap();

    let out = json(&kiln(
        &e,
        &["catchup", "--end-of-day", "--summarize", "--json"],
    ));
    assert_eq!(out["cards"][0]["title"], "Other");
    assert_eq!(out["cards"][0]["summary"], serde_json::Value::Null);
    assert!(
        out["summary_error"]
            .as_str()
            .unwrap()
            .contains("cannot start")
    );
    let both = kiln(&e, &["catchup", "--end-of-day", "--mark-viewed"]);
    assert!(!both.status.success());
}
