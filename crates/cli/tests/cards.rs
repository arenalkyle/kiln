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
        resumed_from: None,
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

    assert_eq!(
        json(&kiln(&e, &["cards", "list", "--json"]))["cards"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let text = kiln(&e, &["cards", "list"]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("open"));
    let shown = json(&kiln(&e, &["cards", "show", &id, "--json"]));
    assert_eq!(shown["id"], id.as_str());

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

fn hook_line(e: &Env, payload: &str) {
    let log = e.dirs.events_dir().join(format!("{S}.jsonl"));
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{S}\",\"payload\":{payload}}}\n",
        format_ts(OffsetDateTime::now_utc())
    );
    append_line(&log, &line).unwrap();
}

/// At `let card = json(&kiln`: The card is resolved with `attach`.
#[test]
fn result_cards_toggle_list_filters_result_and_attach() {
    let e = env();
    seed(&e);
    hook_line(
        &e,
        r#"{"hook_event_name":"Stop","last_assistant_message":"Fixed it.\n\nSee the diff."}"#,
    );
    hook_line(&e, r#"{"hook_event_name":"SessionEnd","reason":"other"}"#);

    let prefs = json(&kiln(&e, &["ticket", "prefs", "KILN-1", "--json"]));
    assert_eq!(prefs["result_cards"], true);
    let off = [
        "ticket",
        "prefs",
        "kiln-1",
        "--result-cards",
        "off",
        "--json",
    ];
    assert_eq!(json(&kiln(&e, &off))["result_cards"], false);
    assert_eq!(prefs["id"], "kiln-1");
    let all = json(&kiln(&e, &["cards", "list", "--all", "--json"]));
    assert_eq!(all["cards"].as_array().unwrap().len(), 1);

    let on = json(&kiln(
        &e,
        &[
            "ticket",
            "prefs",
            "kiln-1",
            "--result-cards",
            "on",
            "--json",
        ],
    ));
    assert_eq!(on["result_cards"], true);
    assert_eq!(
        kiln(&e, &["ticket", "prefs", "kiln-9"]).status.code(),
        Some(2)
    );

    let info = json(&kiln(
        &e,
        &[
            "cards", "list", "--kind", "info", "--ticket", "KILN-1", "--json",
        ],
    ));
    let cards = info["cards"].as_array().unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["kind"], "info");
    assert_eq!(cards[0]["body_md"], "Fixed it.\n\nSee the diff.");
    assert_eq!(cards[0]["meta"]["type"], "session_result");
    let decisions = json(&kiln(
        &e,
        &["cards", "list", "--kind", "decision", "--json"],
    ));
    assert!(decisions["cards"].as_array().unwrap().is_empty());
    let passed = json(&kiln(
        &e,
        &["cards", "list", "--all", "--kind", "decision", "--json"],
    ));
    let passed = passed["cards"].as_array().unwrap();
    assert_eq!(passed.len(), 1);
    assert_eq!(passed[0]["meta"]["type"], "drift");
    assert_eq!(passed[0]["resolved"]["option"], "passed");
    let none = json(&kiln(
        &e,
        &["cards", "list", "--ticket", "kiln-2", "--json"],
    ));
    assert!(none["cards"].as_array().unwrap().is_empty());

    let r = json(&kiln(&e, &["session", "result", S, "--json"]));
    assert_eq!(r["text"], "Fixed it.\n\nSee the diff.");
    assert_eq!(r["source"], "stop_payload");
    let plain = kiln(&e, &["session", "result", S]);
    assert_eq!(
        String::from_utf8_lossy(&plain.stdout).trim_end(),
        "Fixed it.\n\nSee the diff."
    );

    let a = json(&kiln(&e, &["session", "attach", S, "--json"]));
    assert_eq!(a["created"], true);
    let doc = e.ws.tickets_dir().join("kiln-1").join("doc.md");
    let text = std::fs::read_to_string(&doc).unwrap();
    assert!(
        text.starts_with("# First\n\n## Result: Session 0000aaaaaaaa ("),
        "{text}"
    );
    assert!(text.contains("Fixed it.\n\nSee the diff."));
    let card = json(&kiln(
        &e,
        &["cards", "show", cards[0]["id"].as_str().unwrap(), "--json"],
    ));
    assert_eq!(card["resolved"]["option"], "attach");
    let again = json(&kiln(&e, &["session", "attach", S, "--json"]));
    assert_eq!(again["already"], true);
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), text);
}

/// An open review finding card on `S` (written to the cards file like the reviewer does).
fn finding_card(e: &Env, title: &str) -> String {
    use kiln_core::cards::{Card, CardKind, CardOption, CardStore};
    let mut c = Card::new(CardKind::Decision, title, workspace_key_of(&e.ws));
    c.session = kiln_core::session::SessionId::parse(S).ok();
    c.options = ["accept", "dismiss"]
        .iter()
        .map(|k| CardOption {
            key: (*k).into(),
            label: (*k).into(),
            ..Default::default()
        })
        .collect();
    c.meta = serde_json::json!({"type":"review_finding","severity":"high","file":"a.rs",
        "line":2,"title":title,"detail":"d\u{1b}[31m","suggestion":null});
    CardStore::new(e.dirs.cards_file())
        .append_created(&c)
        .unwrap();
    c.id
}

#[test]
fn accepting_a_finding_queues_a_delivery_and_dismissing_does_not() {
    let e = env();
    let a = finding_card(&e, "Bug A");
    let b = finding_card(&e, "Bug B");
    let v = json(&kiln(&e, &["cards", "resolve", &a, "accept", "--json"]));
    assert_eq!(v["resolved"]["option"], "accept");
    assert_eq!(v["delivery"]["status"], "pending");
    assert_eq!(v["delivery"]["session"], S);
    assert!(!v["delivery"]["text"].as_str().unwrap().contains('\u{1b}'));
    assert!(
        !kiln(&e, &["cards", "resolve", &a, "accept"])
            .status
            .success()
    );
    let v = json(&kiln(&e, &["cards", "resolve", &b, "dismiss", "--json"]));
    assert!(v["delivery"].is_null());
    let list = json(&kiln(&e, &["cards", "deliveries", "--json"]));
    assert_eq!(list["deliveries"].as_array().unwrap().len(), 1);
    assert_eq!(list["deliveries"][0]["card"], a);
    let shown = json(&kiln(&e, &["cards", "show", &a, "--json"]));
    assert_eq!(shown["delivery"]["status"], "pending");
    let c = json(&kiln(&e, &["cards", "cancel-delivery", &a, "--json"]));
    assert_eq!(c["status"], "cancelled");
    let pending = json(&kiln(&e, &["cards", "deliveries", "--json"]));
    assert!(pending["deliveries"].as_array().unwrap().is_empty());
    let all = json(&kiln(&e, &["cards", "deliveries", "--all", "--json"]));
    assert_eq!(all["deliveries"].as_array().unwrap().len(), 1);
    assert!(!kiln(&e, &["cards", "cancel-delivery", &a]).status.success());
}
