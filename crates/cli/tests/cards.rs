#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::ticket::create_ticket;
use kiln_core::{Dirs, Workspace};
use serde_json::Value;
use time::OffsetDateTime;

struct Env {
    _tmp: tempfile::TempDir,
    root: std::path::PathBuf,
    ws: Workspace,
    dirs: Dirs,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    Env {
        _tmp: tmp,
        root,
        ws,
        dirs,
    }
}

fn kiln(e: &Env, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(args)
        .arg("--workspace")
        .arg(e.ws.root())
        .env("KILN_CONFIG_DIR", e.root.join("config"))
        .env("KILN_DATA_DIR", e.root.join("data"))
        .output()
        .unwrap()
}

fn json(out: &Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

const S: &str = "0000aaaaaaaa00000001";

/// A Ticket Session on kiln-1 whose prompt names kiln-2.
fn seed(e: &Env) {
    create_ticket(&e.ws, "First", None).unwrap();
    create_ticket(&e.ws, "Second", None).unwrap();
    let log = e.dirs.events_dir().join(format!("{S}.jsonl"));
    let ts = OffsetDateTime::now_utc();
    let started = KilnEvent::SessionStarted {
        binding: Binding::Ticket("kiln-1".into()),
        workspace: workspace_key_of(&e.ws),
        cwd: "/w".into(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        worktree: None,
    };
    append_line(&log, &kiln_line(S, ts, &started)).unwrap();
    let prompt = r#"{"hook_event_name":"UserPromptSubmit","prompt":"now do kiln-2"}"#;
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{S}\",\"payload\":{prompt}}}\n",
        format_ts(ts)
    );
    append_line(&log, &line).unwrap();
}

#[test]
fn empty_list() {
    let e = env();
    let v = json(&kiln(&e, &["cards", "list", "--json"]));
    assert_eq!(v["cards"].as_array().unwrap().len(), 0);
    let out = kiln(&e, &["cards", "show", "nope"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn a_drift_card_is_listed_shown_and_resolved() {
    let e = env();
    seed(&e);
    let v = json(&kiln(&e, &["cards", "list", "--open", "--json"]));
    let cards = v["cards"].as_array().unwrap();
    assert_eq!(cards.len(), 1);
    let c = &cards[0];
    assert_eq!(c["kind"], "decision");
    assert_eq!(c["ticket"], "kiln-1");
    assert_eq!(c["session"], S);
    assert_eq!(c["resolved"], Value::Null);
    let keys: Vec<&str> = c["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["rebind", "keep", "discovered"]);
    let id = c["id"].as_str().unwrap().to_owned();

    // Listing again raises nothing new; text output works.
    assert_eq!(
        json(&kiln(&e, &["cards", "list", "--json"]))["cards"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let text = kiln(&e, &["cards", "list"]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("open"));
    let shown = json(&kiln(&e, &["cards", "show", &id[..12], "--json"]));
    assert_eq!(shown["id"], id.as_str());

    // Bad options and unknown cards fail.
    assert_eq!(
        kiln(&e, &["cards", "resolve", &id, "nope"]).status.code(),
        Some(1)
    );
    assert_eq!(
        kiln(&e, &["cards", "resolve", "zzzz", "keep"])
            .status
            .code(),
        Some(2)
    );

    let done = json(&kiln(&e, &["cards", "resolve", &id, "rebind", "--json"]));
    assert_eq!(done["resolved"]["option"], "rebind");
    assert_eq!(
        json(&kiln(&e, &["cards", "list", "--json"]))["cards"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        json(&kiln(&e, &["cards", "list", "--all", "--json"]))["cards"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let session = json(&kiln(&e, &["session", "show", S, "--json"]));
    assert_eq!(session["binding"]["id"], "kiln-2");
    assert_eq!(
        kiln(&e, &["cards", "resolve", &id, "keep"]).status.code(),
        Some(1)
    );
}
