#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use kiln_core::cards::{Card, CardStore, Label};
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::{Dirs, Workspace};
use serde_json::{Value, json};
use time::OffsetDateTime;

const S: &str = "0000aaaaaaaa00000001";

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    ws: Workspace,
    dirs: Dirs,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("p.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let started = KilnEvent::SessionStarted {
        binding: Binding::Ticket("kiln-1".into()),
        workspace: workspace_key_of(&ws),
        cwd: repo.to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    let log = dirs.events_dir().join(format!("{S}.jsonl"));
    append_line(&log, &kiln_line(S, OffsetDateTime::now_utc(), &started)).unwrap();
    Env {
        _tmp: tmp,
        root,
        repo,
        ws,
        dirs,
    }
}

fn kiln_as(e: &Env, session: Option<&str>, args: &[&str], draft: &Value) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kiln"));
    cmd.args(["result", "--file", "-"])
        .args(args)
        .arg("--workspace")
        .arg(e.ws.root())
        .current_dir(&e.repo)
        .env("KILN_CONFIG_DIR", e.root.join("config"))
        .env("KILN_DATA_DIR", e.root.join("data"))
        .env_remove("KILN_SESSION")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(s) = session {
        cmd.env("KILN_SESSION", s);
    }
    let mut child = cmd.spawn().unwrap();
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(draft.to_string().as_bytes());
    child.wait_with_output().unwrap()
}

fn hand_in(e: &Env, args: &[&str], draft: &Value) -> Output {
    kiln_as(e, Some(S), args, draft)
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn cards(e: &Env) -> Vec<Card> {
    CardStore::new(e.dirs.cards_file()).load().unwrap().cards
}

fn pictures(e: &Env, card: &str) -> Vec<String> {
    let folder = e.ws.root().join(".kiln").join("cards").join(card);
    std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_full_result_makes_one_card() {
    let e = env();
    let out = hand_in(
        &e,
        &[],
        &json!({
            "headline": "Done it",
            "added": ["a flag"],
            "notes": ["check the flag"],
            "pictures": [{"path": "p.png"}],
        }),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let cards = cards(&e);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].title, "Done it");
    assert_eq!(cards[0].label(), Label::Result);
    assert_eq!(pictures(&e, &cards[0].id), ["1.png"]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("handed in: card {}", cards[0].id)
    );
}

#[test]
fn a_partial_result_keeps_its_outcome() {
    let e = env();
    let out = hand_in(
        &e,
        &["--json"],
        &json!({"headline": "Half", "outcome": "partial"}),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let printed: Value = serde_json::from_slice(&out.stdout).unwrap();
    let cards = cards(&e);
    assert_eq!(printed["cards"][0]["id"], json!(cards[0].id));
    let result = json!(cards[0].result);
    assert_eq!(result["content"]["outcome"], "partial");
}

#[test]
fn an_invalid_result_is_refused_with_every_rule() {
    let e = env();
    let out = hand_in(&e, &[], &json!({"notes": ["1", "2", "3", "4", "5", "6"]}));
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    let text = stderr(&out);
    assert!(
        text.contains("error: the result was not handed in:"),
        "{text}"
    );
    assert!(text.contains("- headline is missing"), "{text}");
    assert!(text.contains("- notes has 6 items, at most 5"), "{text}");
    assert!(cards(&e).is_empty());
}

#[test]
fn check_writes_nothing() {
    let e = env();
    let out = hand_in(
        &e,
        &["--check", "--json"],
        &json!({"headline": "Done it", "pictures": [{"path": "p.png"}]}),
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        r#"{"valid":true}"#
    );
    assert!(cards(&e).is_empty());
    assert!(!e.ws.root().join(".kiln").join("cards").exists());
}

#[test]
fn a_second_hand_in_replaces_the_first() {
    let e = env();
    let first = hand_in(
        &e,
        &[],
        &json!({"headline": "one", "pictures": [{"path": "p.png"}]}),
    );
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    let second = hand_in(&e, &[], &json!({"headline": "two"}));
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    let cards = cards(&e);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].title, "two");
    assert!(pictures(&e, &cards[0].id).is_empty());
}

#[test]
fn the_help_says_a_card_without_a_ticket_moves() {
    let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(["result", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&out.stdout);
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        help.contains("without a Ticket moves to the Ticket"),
        "{help}"
    );
    assert!(
        help.contains("already has an open card")
            && help.contains("without a Ticket stays as it is"),
        "{help}"
    );
}

#[test]
fn outside_a_session_it_is_refused() {
    let e = env();
    let out = kiln_as(&e, None, &[], &json!({"headline": "Done it"}));
    assert_ne!(out.status.code(), Some(0));
    assert!(
        stderr(&out).contains("KILN_SESSION is not set"),
        "{}",
        stderr(&out)
    );
}
