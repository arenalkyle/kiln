//! `kiln retro`: facts, list and a Ticket's sum, none of which asks a model.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::process::{Command, Output};

use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::{Dirs, Workspace};
use serde_json::{Value, json};
use time::OffsetDateTime;

const ID: &str = "0000aaaaaaaa00000001";

struct Env {
    tmp: tempfile::TempDir,
    ws: Workspace,
}

fn kiln(e: &Env, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(args)
        .arg("--workspace")
        .arg(e.ws.root())
        .env("KILN_CONFIG_DIR", e.tmp.path().join("config"))
        .env("KILN_DATA_DIR", e.tmp.path().join("data"))
        .env_remove("KILN_SESSION")
        .output()
        .unwrap()
}

fn read(e: &Env, args: &[&str]) -> Value {
    let o = kiln(e, args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

/// An ended Session with one command, big enough to wait for the retro.
fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let transcript = tmp.path().join("t.jsonl");
    let line = json!({"type": "assistant", "timestamp": "2026-12-24T10:00:00Z", "uuid": "a",
        "requestId": "r", "message": {"id": "m", "model": "claude-haiku-5-5",
            "role": "assistant", "usage": {"input_tokens": 1, "output_tokens": 300_000},
            "content": [{"type": "tool_use", "id": "t", "name": "Bash",
                "input": {"command": "cargo test"}}]}});
    fs::write(&transcript, format!("{line}\n")).unwrap();
    let log = dirs.events_dir().join(format!("{ID}.jsonl"));
    let started = KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: workspace_key_of(&ws),
        cwd: tmp.path().to_string_lossy().into_owned(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    append_line(&log, &kiln_line(ID, now, &started)).unwrap();
    let payload = json!({"hook_event_name": "UserPromptSubmit", "prompt": "hi",
        "transcript_path": transcript.to_string_lossy()});
    let hook = format!(
        "{{\"v\":1,\"ts\":\"2026-12-24T10:00:00Z\",\"session\":\"{ID}\",\"payload\":{payload}}}\n"
    );
    append_line(&log, &hook).unwrap();
    let ended = KilnEvent::SessionEnded {
        reason: "exit".into(),
    };
    append_line(&log, &kiln_line(ID, now, &ended)).unwrap();
    Env { tmp, ws }
}

#[test]
fn facts_and_lists_need_no_model() {
    let e = env();
    let facts = read(&e, &["retro", "run", "--facts"]);
    assert_eq!(facts[0]["session"], ID);
    assert_eq!(facts[0]["facts"]["commands"][0]["form"], "cargo test");
    let one = read(&e, &["retro", "run", ID, "--facts"]);
    assert_eq!(one["commands"][0]["runs"], 1);

    let off = kiln(&e, &["retro", "run"]);
    assert!(!off.status.success());
    assert!(String::from_utf8_lossy(&off.stderr).contains("off"));
    let list = read(&e, &["retro", "list", "--json"]);
    assert_eq!(list["sessions"], json!([]));
    assert!(!e.ws.root().join(".kiln").join("retro").exists());
}

#[test]
fn a_ticket_adds_up_its_sub_tickets() {
    let e = env();
    for title in ["Parent", "Child"] {
        let o = kiln(&e, &["create", title]);
        assert!(o.status.success());
    }
    let o = kiln(&e, &["update", "kiln-2", "--parent", "kiln-1"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let dir = e.ws.root().join(".kiln").join("retro");
    fs::create_dir_all(&dir).unwrap();
    for (session, ticket, used, difficulty) in
        [("s1", "kiln-1", 100, 1.0), ("s2", "kiln-2", 300, 3.0)]
    {
        let record = json!({"v": 1, "session": session, "ticket": ticket,
            "read": "2026-12-24T10:00:00Z", "used": used, "difficulty": difficulty,
            "summary": "s", "findings": [], "facts": facts_of(used),
            "Retro": {"calls": 1}});
        fs::write(dir.join(format!("{session}.json")), record.to_string()).unwrap();
    }
    let sum = read(&e, &["retro", "show", "kiln-1", "--json"]);
    assert_eq!(sum["sessions"], 2);
    assert_eq!(sum["tokens"]["output"], 400);
    assert_eq!(sum["difficulty"], 2.5);
    assert_eq!(sum["Retro"]["calls"], 2);
    assert_eq!(read(&e, &["retro", "show", "s2", "--json"])["used"], 300);
}

#[test]
fn control_characters_are_not_printed() {
    let e = env();
    let dir = e.ws.root().join(".kiln").join("retro");
    fs::create_dir_all(&dir).unwrap();
    let record = json!({"v": 1, "session": "s1", "ticket": "kiln-1",
        "read": "2026-12-24T10:00:00Z", "used": 1, "difficulty": 1.0,
        "summary": "a\u{1b}[2Jb", "facts": facts_of(1), "Retro": {"calls": 1},
        "findings": [{"kind": "script", "pattern": "c\u{7}d", "action": "e\rf"}]});
    fs::write(dir.join("s1.json"), record.to_string()).unwrap();
    let o = kiln(&e, &["retro", "show", "s1"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout).replace("\r\n", "\n");
    assert!(out.chars().all(|c| c == '\n' || !c.is_control()), "{out:?}");
    assert!(out.contains("a [2Jb") && out.contains("c d: e f"), "{out}");
}

fn facts_of(output: u64) -> Value {
    let mut facts = serde_json::to_value(kiln_core::retro::Facts::default()).unwrap();
    facts["usage"] = json!([{"model": "m", "agent": "main", "stage": null, "cost_micros": null,
        "tokens": {"input": 0, "cache_write": 0, "cache_read": 0, "output": output}}]);
    facts
}
