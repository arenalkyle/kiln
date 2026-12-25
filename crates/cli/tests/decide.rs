#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use kiln_core::cards::CardStore;
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::pr_card::{self, PrFacts};
use kiln_core::session::{Binding, SessionId, workspace_key_of};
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

/// A Workspace and a Ticket Session whose folder is `repo`.
fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("a.rs"), "x").unwrap();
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

/// At `let _ = …`: A command that refuses before reading closes the pipe.
fn kiln_as(e: &Env, session: Option<&str>, args: &[&str], stdin: &[u8]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kiln"));
    cmd.args(args)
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
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
}

fn kiln(e: &Env, args: &[&str]) -> Output {
    kiln_as(e, Some(S), args, b"")
}

fn value(out: &Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn flags<'a>(question: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec![
        "decide",
        "--question",
        question,
        "--answer",
        "Keep the old one.",
        "--option",
        "Keep|speed|safety|I leave it",
        "--option",
        "Swap|safety|speed|I replace it",
        "--recommend",
        "1",
        "--json",
    ];
    args.extend_from_slice(extra);
    args
}

fn cards(e: &Env) -> Vec<Value> {
    value(&kiln(e, &["cards", "list", "--all", "--json"]))["cards"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn flags_raise_a_card_and_show_returns_every_field() {
    let e = env();
    std::fs::write(e.repo.join("p.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let v = value(&kiln(
        &e,
        &flags(
            "Which parser?",
            &["--urgent", "--file", "a.rs:3", "--diff", "--image", "p.png"],
        ),
    ));
    assert_eq!(v["existing"], false);
    let id = v["id"].as_str().unwrap();
    let c = value(&kiln(&e, &["cards", "show", id, "--json"]));
    assert_eq!(c["kind"], "decision");
    assert_eq!(c["title"], "Which parser?");
    assert_eq!(c["answer"], "Keep the old one.");
    assert_eq!(c["urgent"], true);
    assert_eq!(c["session"], S);
    assert_eq!(c["ticket"], "kiln-1");
    assert_eq!(c["meta"], json!({"type": "agent_decision"}));
    assert_eq!(
        c["options"][0],
        json!({"key": "1", "label": "Keep", "gives": "speed", "gets": "safety",
               "effect": "I leave it", "recommended": true})
    );
    assert_eq!(c["options"][1]["key"], "2");
    assert!(c["options"][1].get("recommended").is_none());
    assert_eq!(c["evidence"]["diff"], true);
    assert_eq!(c["evidence"]["files"][0]["line"], 3);
    let file = c["evidence"]["files"][0]["path"].as_str().unwrap();
    assert!(file.ends_with("a.rs"), "{file}");
    assert!(c["evidence"]["image"].as_str().unwrap().ends_with("p.png"));
    let text = String::from_utf8(kiln(&e, &["cards", "show", id]).stdout).unwrap();
    for part in [
        "answer:   Keep the old one.",
        "(recommended)",
        "I replace it",
    ] {
        assert!(text.contains(part), "{text}");
    }
}

#[test]
fn json_input_takes_stdin_and_the_files_windows_writes() {
    let e = env();
    let option = |label: &str, recommended: bool| {
        json!({"label": label, "gives": "a", "gets": "b", "effect": "c",
               "recommended": recommended})
    };
    let card = |question: &str| {
        json!({"question": question, "answer": "Yes.",
               "options": [option("A", true), option("B", false)],
               "evidence": {"files": ["a.rs"]}})
        .to_string()
    };
    let args = ["decide", "--json-input", "-", "--json"];
    let bom = format!("\u{feff}{}", card("From stdin é?"));
    let v = value(&kiln_as(&e, Some(S), &args, bom.as_bytes()));
    assert_eq!(v["title"], "From stdin é?");

    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(
        card("From a file é?")
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    std::fs::write(e.repo.join("card.json"), utf16).unwrap();
    let v = value(&kiln(
        &e,
        &["decide", "--json-input", "card.json", "--json"],
    ));
    assert_eq!(v["title"], "From a file é?");

    let out = kiln_as(&e, Some(S), &args, br#"{"questoin": "?"}"#);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("questoin"));
    let out = kiln(&e, &["decide", "--json-input", "-", "--urgent"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(cards(&e).len(), 2);
}

#[test]
fn every_broken_rule_at_once_exit_2_and_nothing_written() {
    let e = env();
    std::fs::write(e.root.join("secret"), "x").unwrap();
    let out = kiln(
        &e,
        &[
            "decide",
            "--question",
            "no mark",
            "--answer",
            "One. Two.",
            "--option",
            "only|two",
            "--recommend",
            "7",
            "--file",
            "../secret",
            "--replaces",
            "nope",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    for part in [
        "question must end",
        "2 sentences",
        "4 needed",
        "1 options",
        "--recommend 7",
        "0 options recommended",
        "option 1 effect is missing",
        "outside",
        "replaces:",
    ] {
        assert!(err.contains(part), "{part}: {err}");
    }
    assert!(!e.dirs.cards_file().exists());
    assert!(!e.dirs.cards_file().with_extension("lock").exists());
}

#[test]
fn check_writes_nothing_and_a_session_is_required() {
    let e = env();
    let out = kiln(&e, &flags("Check only?", &["--check"]));
    assert_eq!(value(&out), json!({"ok": true}));
    assert!(!e.dirs.cards_file().exists());
    assert!(!e.dirs.cards_file().with_extension("lock").exists());

    let out = kiln_as(&e, None, &flags("No session?", &[]), b"");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("KILN_SESSION is not set"));
    let out = kiln_as(&e, Some("0000bbbbbbbb"), &flags("Unknown?", &[]), b"");
    assert_eq!(out.status.code(), Some(2));
    assert!(!e.dirs.cards_file().exists());
}

/// At `assert_eq!(value(&kiln(&e, &flags("Two?", …`: At the limit a duplicate still answers, and a
/// replacement still fits.
#[test]
fn duplicates_the_limit_and_replacing() {
    let e = env();
    let first = value(&kiln(&e, &flags("One?", &[])));
    let again = value(&kiln(&e, &flags("One?", &[])));
    assert_eq!(again["existing"], true);
    assert_eq!(again["id"], first["id"]);
    value(&kiln(&e, &flags("Two?", &[])));
    value(&kiln(&e, &flags("Three?", &[])));
    let out = kiln(&e, &flags("Four?", &[]));
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("3 open cards"));
    assert_eq!(cards(&e).len(), 3);
    assert_eq!(value(&kiln(&e, &flags("Two?", &[])))["existing"], true);

    let old = first["id"].as_str().unwrap();
    let new = value(&kiln(&e, &flags("One, again?", &["--replaces", old])));
    assert_eq!(new["created"], first["created"]);
    let all = cards(&e);
    assert_eq!(all.len(), 4);
    assert_eq!(all[0]["resolved"]["option"], "replaced");
    assert_eq!(all.iter().filter(|c| c["resolved"].is_null()).count(), 3);
    let out = kiln(&e, &flags("Once more?", &["--replaces", old]));
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        value(&kiln(
            &e,
            &flags("One?", &["--replaces", new["id"].as_str().unwrap()])
        ))["existing"],
        false
    );
}

#[test]
fn replacing_with_an_open_question_and_retrying_a_replacement() {
    let e = env();
    let a = value(&kiln(&e, &flags("A?", &[])));
    let b = value(&kiln(&e, &flags("B?", &[])));
    let a = a["id"].as_str().unwrap();
    let out = value(&kiln(&e, &flags("B?", &["--replaces", a])));
    assert_eq!((&out["id"], &out["existing"]), (&b["id"], &json!(true)));
    assert_eq!(cards(&e)[0]["resolved"]["option"], "replaced");

    let old = b["id"].as_str().unwrap();
    let new = value(&kiln(&e, &flags("C?", &["--replaces", old])));
    let again = value(&kiln(&e, &flags("C?", &["--replaces", old])));
    assert_eq!(
        (&again["id"], &again["existing"]),
        (&new["id"], &json!(true))
    );
    assert_eq!(cards(&e).len(), 3);
}

#[test]
fn the_user_answers_and_the_agent_cannot_answer_its_own_card() {
    let e = env();
    let card = value(&kiln(&e, &flags("Mine?", &[])));
    let id = card["id"].as_str().unwrap();
    let out = kiln(&e, &["cards", "resolve", id, "1"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("your own question"));

    let aside = value(&kiln_as(
        &e,
        None,
        &["cards", "put-aside", id, "--json"],
        b"",
    ));
    assert_eq!(aside["put_aside"], true);
    let back = value(&kiln_as(
        &e,
        None,
        &["cards", "put-aside", id, "--undo", "--json"],
        b"",
    ));
    assert_eq!(back["put_aside"], false);

    let args = [
        "cards", "resolve", id, "other", "--text", "Neither", "--json",
    ];
    let done = value(&kiln_as(&e, None, &args, b""));
    assert_eq!(done["resolved"]["option"], "other");
    assert_eq!(done["resolved"]["text"], "Neither");
    assert_eq!(done["delivery"]["status"], "pending");
}

/// The command the Primer shows as an example is one `kiln decide` accepts.
///
/// Every value is either a bare number or double-quoted.
#[test]
fn the_primer_example_is_a_valid_card() {
    let e = env();
    let primer = kiln_core::primer::build_primer(&Binding::Scratch, None, &[]);
    let line = primer
        .lines()
        .find(|l| l.starts_with("- `kiln decide "))
        .unwrap();
    let command = line.trim_start_matches("- `kiln ").trim_end_matches('`');
    let mut args = Vec::new();
    for (i, part) in command.split('"').enumerate() {
        if i % 2 == 1 {
            args.push(part);
        } else {
            args.extend(part.split_whitespace());
        }
    }
    args.push("--check");
    let out = kiln(&e, &args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_label_is_kept_and_only_the_agents_labels_are_taken() {
    let e = env();
    let v = value(&kiln(&e, &flags("Which parser?", &["--label", "skill"])));
    assert_eq!(v["label"], "skill");
    let plain = value(&kiln(&e, &flags("Which lexer?", &[])));
    assert_eq!(plain["label"], "decision");
    for wrong in ["pr", "result", "finding", "nonsense"] {
        let out = kiln(&e, &flags("Which other?", &["--label", wrong]));
        assert_eq!(out.status.code(), Some(2), "{wrong}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("is not decision, skill"));
    }
    assert_eq!(cards(&e).len(), 2);
}

/// No `gh` is on `PATH`, so nothing can reach GitHub.
#[test]
fn a_pull_request_card_is_shown_and_keeps_the_error_of_gh() {
    let e = env();
    let facts = PrFacts {
        repo: "acme/widget".into(),
        number: 7,
        title: "feat: widgets".into(),
        base: "main".into(),
        head: "aaa".into(),
        ..PrFacts::default()
    };
    let mut card = pr_card::new_card(workspace_key_of(&e.ws), &facts);
    card.session = Some(SessionId::parse(S).unwrap());
    CardStore::new(e.dirs.cards_file())
        .append_created(&card)
        .unwrap();

    let shown = value(&kiln(&e, &["cards", "show", &card.id, "--json"]));
    assert_eq!(shown["label"], "pr");
    assert_eq!(shown["meta"]["number"], 7);
    let text = kiln(&e, &["cards", "show", &card.id]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("acme/widget#7 into main"));

    let mut loose = pr_card::new_card(workspace_key_of(&e.ws), &facts);
    loose.session = None;
    CardStore::new(e.dirs.cards_file())
        .append_created(&loose)
        .unwrap();
    for (session, id) in [(S, &card.id), ("0000bbbbbbbb", &card.id), (S, &loose.id)] {
        for option in ["merge", "discard"] {
            let out = resolve_without_gh(&e, Some(session), &[id, option]);
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{err}");
            assert!(err.contains("only the user merges or discards"), "{err}");
        }
        let chat = resolve_without_gh(&e, Some(session), &[id, "chat", "--json"]);
        assert_eq!(value(&chat)["resolved"], Value::Null);
    }

    for extra in [&[][..], &["--json"]] {
        let args = [&[card.id.as_str(), "merge"], extra].concat();
        let out = resolve_without_gh(&e, None, &args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{err}");
        assert!(err.contains("stays open: gh is not installed"), "{err}");
    }
    // Chat does not fail on the note the failed merge left.
    for extra in [&[][..], &["--json"]] {
        let args = [&[card.id.as_str(), "chat"], extra].concat();
        let out = resolve_without_gh(&e, None, &args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{err}");
    }
    assert_eq!(cards(&e)[0]["resolved"], Value::Null);
}

/// `cards resolve` with no `gh` on `PATH`.
fn resolve_without_gh(e: &Env, session: Option<&str>, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kiln"));
    cmd.args(["cards", "resolve"])
        .args(args)
        .arg("--workspace")
        .arg(e.ws.root())
        .env("KILN_CONFIG_DIR", e.root.join("config"))
        .env("KILN_DATA_DIR", e.root.join("data"))
        .env("PATH", &e.repo)
        .env_remove("KILN_SESSION")
        .stdin(Stdio::null());
    if let Some(s) = session {
        cmd.env("KILN_SESSION", s);
    }
    cmd.output().unwrap()
}

#[test]
fn a_proposal_is_raised_once_and_only_the_user_saves_it() {
    let e = env();
    std::fs::write(
        e.repo.join("SKILL.md"),
        "---\nname: run-tests\ndescription: How to run them.\n---\n",
    )
    .unwrap();
    let args = [
        "propose",
        "skill",
        "--file",
        "SKILL.md",
        "--why",
        "It saves finding the steps again.",
        "--json",
    ];
    let card = value(&kiln(&e, &args));
    assert_eq!(card["label"], "skill");
    assert_eq!(value(&kiln(&e, &args))["existing"], true);
    let id = card["id"].as_str().unwrap();
    let user = e.root.join("user");
    for session in [Some(S), None] {
        let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
            .args(["cards", "resolve", id, "save_all", "--workspace"])
            .arg(e.ws.root())
            .env("KILN_CONFIG_DIR", e.root.join("config"))
            .env("KILN_DATA_DIR", e.root.join("data"))
            .env("CLAUDE_CONFIG_DIR", &user)
            .env_remove("KILN_SESSION")
            .envs(session.map(|s| ("KILN_SESSION", s)))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!out.status.success());
    }
    assert!(!user.exists());
    let long = ["propose", "skill", "--file", "SKILL.md", "--why", "a. b"];
    std::fs::write(e.repo.join("SKILL.md"), "x".repeat(9000)).unwrap();
    let out = kiln(&e, &long);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("9000 bytes"));
}
