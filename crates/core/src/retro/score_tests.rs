//! The call, the answer's form, the records and the queue, with a fake `claude`.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use time::OffsetDateTime;

use super::score::{self, Input, Kind};
use super::store::{self, Retro, due};
use super::{CommandFacts, Facts, FileCount};
use crate::Dirs;
use crate::accounts::{ENV_CLAUDE_DIR, LOGIN_ENV};
use crate::session::{Binding, SessionRecord, SessionState};
use crate::settings::Account;
use crate::settings::Settings;
use crate::workspace::Workspace;

const A: &str = "0000aaaaaaaa00000001";
const B: &str = "0000bbbbbbbb00000002";

fn at(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000 + secs).unwrap()
}

fn patterns(of: &[&str]) -> BTreeSet<String> {
    of.iter().map(|p| (*p).to_owned()).collect()
}

fn answer(difficulty: f64, pattern: &str) -> String {
    json!({
        "difficulty": difficulty,
        "usage": "Running the tests again and again.",
        "findings": [{"kind": "script", "pattern": pattern, "action": "Save it as a Script."}],
    })
    .to_string()
}

#[test]
fn an_answer_must_fit_the_form() {
    let known = patterns(&["cargo test"]);
    let good = score::parse(&answer(2.3, "cargo test"), &known).unwrap();
    assert!((good.difficulty - 2.3).abs() < 1e-9);
    assert_eq!(good.findings[0].kind, Kind::Script);
    let fenced = format!("```json\n{}\n```", answer(0.0, "cargo test"));
    assert!(score::parse(&fenced, &known).is_some());

    for bad in [
        "not json".to_owned(),
        format!("Here it is: {}", answer(2.0, "cargo test")),
        answer(5.1, "cargo test"),
        answer(2.25, "cargo test"),
        answer(2.0, "npm test"),
        answer(2.0, "cargo test").replace("script", "magic"),
        answer(2.0, "cargo test").replace("Running", &"x".repeat(400)),
        answer(2.0, "cargo test").replace("Running", &"x".repeat(4000)),
    ] {
        assert_eq!(score::parse(&bad, &known), None, "{bad}");
    }
    let finding = json!({"kind": "rule", "pattern": "cargo test", "action": "a"});
    let four = json!({"difficulty": 1.0, "usage": "u", "findings": vec![finding; 4]});
    assert_eq!(score::parse(&four.to_string(), &known), None);
}

#[test]
fn secrets_and_absolute_paths_are_scrubbed() {
    let text = "error in /home/me/proj/a.rs and C:\\Users\\me\\a.rs\n\
                password=hunter2\n\
                key ghp_abcdefghij0123456789 id a1b2c3d4e5f6a7b8c9d0e1\n\
                see crates/core/src/lib.rs\n\
                -----BEGIN PRIVATE KEY-----\nMIIEow";
    let out = score::scrub(text);
    for gone in ["/home", "Users", "hunter2", "ghp_", "a1b2c3", "MIIEow"] {
        assert!(!out.contains(gone), "{gone} in {out}");
    }
    assert!(out.contains("crates/core/src/lib.rs"));

    let spoken = "Most tokens went on /home/me/a/b.rs";
    let reply = answer(1.0, "cargo test").replace("Running the tests again and again.", spoken);
    let parsed = score::parse(&reply, &patterns(&["cargo test"])).unwrap();
    assert_eq!(parsed.usage, "Most tokens went on <path>");
}

#[test]
fn paths_are_found_inside_words_and_with_spaces() {
    for (text, want) in [
        ("see file:///home/someone/a/b.rs", "see file:<path>"),
        ("error:/home/someone/a.rs: no such", "error:<path>: no such"),
        ("at C:\\Users\\Some Name\\proj\\a.rs", "at <path>"),
        (
            "at C:\\Users\\Some Name\\a.rs and more",
            "at <path> and more",
        ),
        ("cd /home/Some Name && ls", "cd <path> && ls"),
        ("open \"/Users/Some Name/x\" now", "open \"<path>\" now"),
        ("cc -I/usr/some/include", "cc -I<path>"),
        ("--out=/somedir", "--out=<path>"),
        (
            "see https://example.com/a/b and ./src/lib.rs",
            "see https://example.com/a/b and ./src/lib.rs",
        ),
    ] {
        assert_eq!(score::scrub(text), want, "{text}");
    }
}

#[test]
fn passwords_and_slashed_keys_are_scrubbed() {
    for (text, gone) in [
        ("DB_PWD=hunter2", "hunter2"),
        ("PWD: Sup3rS3cret!", "Sup3r"),
        ("key Ab3/Cd9/Ef2Gh4+Ij5Kl6Mn7Op8 end", "Cd9"),
        ("aB3dE/fG7hI9jK/lM2nOpQrStUv", "fG7hI"),
    ] {
        let out = score::scrub(text);
        assert!(!out.contains(gone), "{gone} in {out}");
    }
    for kept in [
        "run pwd first",
        "crates/core/src/retro/score_tests.rs",
        "src/Win32/WindowHandle.rs",
    ] {
        assert_eq!(score::scrub(kept), kept);
    }
}

#[test]
fn home_paths_are_found_after_any_edge() {
    for text in [
        "\u{2018}/home/zed/x\u{2019}",
        "\u{201c}C:\\Users\\zed\\x\u{201d}",
        "\u{2192}/home/zed/x",
        "\u{8def}\u{5f84}/home/zed/x",
        "\u{8def}\u{5f84}C:\\Users\\zed\\x",
        "\x1b[31m/home/zed/x\x1b[0m",
        "in\x1b[1m/home/zed/x",
        "/home/\x1b[01;31mzed\x1b[0m/x",
        "\x1b]8;;file:///home/zed/x\x1b\\link\x1b]8;;\x1b\\ /home/zed/y",
        r"\u001b[32m/home/zed/x\u001b[0m",
        r"\x1b[32mC:\Users\zed\x",
        r#"{"out":"a\n/home/zed/x\tC:\\Users\\zed\r~/zed"}"#,
        r"a\n\\zed\share",
        r"\u2192/home/zed/x",
        "**/home/zed/proj**",
        "_/Users/zed/proj_",
        "-/home/zed/proj",
        "+/home/zed/proj",
        "(x)/home/zed/proj",
        r"\Users\zed\proj",
        "~zed/proj",
        "see **~zed/proj**",
        "vscode://file/home/zed/a",
        "vscode://file/c%3A/Users/zed/a",
        "vscode-remote://wsl+Ubuntu/home/zed/a",
    ] {
        let out = score::scrub(text);
        assert!(!out.contains("zed"), "{text:?} -> {out:?}");
    }
    for kept in [
        "https://example.com/home/a and ./home/a/b",
        "src/home/index.rs and app/Users/list.rs",
        "donn\u{e9}es/a/b and ~5 ms",
        r"dir\Users\list",
    ] {
        assert_eq!(score::scrub(kept), kept);
    }
    let reply = answer(1.0, "cargo test").replace(
        "Running the tests again and again.",
        "Read \\u001b[31m/home/zed/a",
    );
    let parsed = score::parse(&reply, &patterns(&["cargo test"])).unwrap();
    assert!(!parsed.usage.contains("zed"), "{}", parsed.usage);
}

#[test]
fn assigned_passwords_are_scrubbed_however_written() {
    for text in [
        "export DB_PASS=hunter2horse",
        "SMTP_PASS=hunter2horse",
        "SMTP_PASS: hunter2horse",
        "DBPASS = 'hunter2horse'",
        "dbPass := \"hunter2horse\"",
        "db-pass: hunter2horse",
        "db.pass=hunter2horse",
        "SSH_KEY_PASSPHRASE=hunter2horse",
        "passwd: hunter2horse",
        "cmd --password=hunter2horse",
        "cmd --pass=hunter2horse",
        "pass: hunter2horse",
        "  - pass: hunter2horse",
        "{\"user\":\"a\",\"pass\":\"hunter2horse\"}",
        r#"{\"DB_PASS\": \"hunter2horse\"}"#,
        "$env:DB_PASS=\"hunter2horse\"",
        "env[\"DB_PASS\"] = \"hunter2horse\"",
        "('pass' => 'hunter2horse')",
        "**DB_PASS**: hunter2horse",
        "\u{201c}DB_PASS\u{201d}: hunter2horse",
        "`DB_PWD`=hunter2horse",
        "DB_PASS+=hunter2horse",
    ] {
        let out = score::scrub(text);
        assert!(!out.contains("hunter2"), "{text:?} -> {out:?}");
    }
    for kept in [
        "the tests pass: all of them",
        "3 passed: 0 failed",
        "bypass=true compass: north",
        "crate::pass::run",
        "passes=3",
    ] {
        assert_eq!(score::scrub(kept), kept);
    }
}

#[test]
fn control_characters_leave_the_models_words() {
    let spoken = "a\u{1b}[2Jb\u{7}c";
    let reply = json!({"difficulty": 1.0, "usage": spoken,
        "findings": [{"kind": "rule", "pattern": "p", "action": spoken}]});
    let parsed = score::parse(&reply.to_string(), &patterns(&["p"])).unwrap();
    // The escape sequence goes whole; the bell becomes a space.
    assert_eq!(parsed.usage, "ab c");
    assert_eq!(parsed.findings[0].action, "ab c");
}

#[test]
fn the_first_account_drops_a_further_accounts_login() {
    let dirs = Dirs::new("config", "data");
    let mut settings = Settings::default();
    settings.accounts.push(Account {
        id: "work".into(),
        dir: Some("elsewhere".into()),
        ..Account::default()
    });
    let envs = |account: Option<&str>, inherited: &Path| {
        let mut cmd = Command::new("claude");
        score::account_env(&mut cmd, &settings, &dirs, account, Some(inherited)).map(|()| {
            cmd.get_envs()
                .map(|(k, v)| (k.to_string_lossy().into_owned(), v.is_some()))
                .collect::<Vec<_>>()
        })
    };
    let further = dirs.data_dir().join("elsewhere");
    for inherited in [
        further.clone(),
        dirs.data_dir().join("accounts").join("gone"),
    ] {
        let got = envs(None, &inherited).unwrap();
        for name in LOGIN_ENV.into_iter().chain([ENV_CLAUDE_DIR]) {
            assert!(got.contains(&(name.to_owned(), false)), "{name}: {got:?}");
        }
    }
    assert_eq!(envs(None, Path::new("own")).unwrap(), []);
    let got = envs(Some("work"), Path::new("own")).unwrap();
    assert!(got.contains(&(ENV_CLAUDE_DIR.to_owned(), true)), "{got:?}");
    assert!(envs(Some("gone"), Path::new("own")).is_err());
}

#[test]
fn a_removed_first_account_hands_its_calls_to_the_added_one() {
    let dirs = Dirs::new("config", "data");
    let mut settings = Settings {
        first_account_removed: true,
        ..Settings::default()
    };
    let call = |settings: &Settings| {
        let mut cmd = Command::new("claude");
        score::account_env(&mut cmd, settings, &dirs, None, None).map(|()| {
            cmd.get_envs()
                .find(|(k, _)| *k == ENV_CLAUDE_DIR)
                .and_then(|(_, v)| v.map(std::path::PathBuf::from))
        })
    };
    let error = call(&settings).unwrap_err();
    assert!(
        error.to_string().contains("Add an account first"),
        "{error}"
    );
    settings.accounts.push(Account {
        id: "work".into(),
        dir: Some("elsewhere".into()),
        ..Account::default()
    });
    assert_eq!(
        call(&settings).unwrap(),
        Some(dirs.data_dir().join("elsewhere"))
    );
}

#[test]
fn a_removed_account_is_an_error_and_calls_nothing() {
    let mut w = World::new();
    w.session(A, 0, 500);
    w.session(B, 100, 500);
    w.sessions[0].account = Some("gone".into());
    w.replies(&answer(1.0, "cargo test"), 90);
    assert!(w.retro().read(A, at(1000)).is_err());
    assert_eq!(w.calls(), 0);
    let run = w.retro().run(|| at(1000), || None).unwrap();
    assert!(run.stopped.unwrap().contains("gone"));
    assert_eq!((run.read.len(), run.waiting), (1, 1));
    assert!(store::record(&w.ws, A).is_none());
}

#[test]
fn a_second_retro_waits_its_turn() {
    let mut w = World::new();
    w.session(A, 0, 500);
    w.replies(&answer(1.0, "cargo test"), 90);
    fs::create_dir_all(w.dirs.data_dir()).unwrap();
    let held = fs::File::create(w.dirs.data_dir().join("retro.lock")).unwrap();
    held.try_lock().unwrap();
    for error in [
        w.retro().read(A, at(1000)).unwrap_err(),
        w.retro().run(|| at(1000), || None).unwrap_err(),
    ] {
        assert!(error.to_string().contains("another one is running"));
    }
    assert_eq!(w.calls(), 0);
    assert!(store::running(&w.dirs));
    drop(held);
    assert!(!store::running(&w.dirs));
}

#[test]
fn a_huge_session_stays_within_the_size_limit() {
    let form = |i: u64| format!("tool{i} {}", "<str> ".repeat(30));
    let facts = Facts {
        commands: (0..5000)
            .map(|i| CommandFacts {
                form: form(i),
                runs: 2,
                failed: 1,
                output_chars: 100_000,
            })
            .collect(),
        reads: (0..5000)
            .map(|i| FileCount {
                file: format!("src/{}{i}.rs", "deep/".repeat(40)),
                count: 9,
            })
            .collect(),
        ..Facts::default()
    };
    let (message, known) = score::prompt(&Input {
        facts,
        excerpts: Vec::new(),
    });
    assert!(message.len() < 50_000, "{}", message.len());
    assert!(serde_json::from_str::<Value>(&message).is_ok());
    assert!(known.contains(&form(0)));
}

#[test]
fn which_sessions_are_due() {
    assert!(!due(false, true, 900, 100, None));
    assert!(due(true, false, 101, 100, None));
    assert!(!due(true, false, 100, 100, None));
    assert!(due(true, true, 0, 100, None));
    assert!(!due(true, true, 150, 100, Some(100)));
    assert!(due(true, false, 200, 100, Some(100)));
}

struct World {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    settings: Settings,
    sessions: Vec<SessionRecord>,
}

/// A `claude` that notes its arguments and prints `reply.json`.
pub(super) fn fake_claude(dir: &Path) -> PathBuf {
    let reply = dir.join("reply.json");
    let args = dir.join("args.txt");
    let (reply, args) = (reply.display(), args.display());
    if cfg!(windows) {
        let path = dir.join("claude.cmd");
        let script = format!("@echo off\r\necho %* >> \"{args}\"\r\ntype \"{reply}\"\r\n");
        fs::write(&path, script).unwrap();
        path
    } else {
        let path = dir.join("claude");
        let script = format!("#!/bin/sh\necho \"$@\" >> '{args}'\ncat '{reply}'\n");
        fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }
}

impl World {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        fs::create_dir_all(dirs.events_dir()).unwrap();
        let mut settings = Settings {
            agent_command: format!("\"{}\"", fake_claude(tmp.path()).display()),
            ..Settings::default()
        };
        settings.retro.on = true;
        settings.retro.min_tokens = 100;
        Self {
            tmp,
            ws,
            dirs,
            settings,
            sessions: Vec::new(),
        }
    }

    fn replies(&self, result: &str, output_tokens: u64) {
        let reply = json!({
            "is_error": false, "result": result, "total_cost_usd": 0.002,
            "usage": {"input_tokens": 700, "output_tokens": output_tokens},
        });
        fs::write(self.tmp.path().join("reply.json"), reply.to_string()).unwrap();
    }

    /// An ended Session that ran `cargo test` and used `tokens` output tokens.
    fn session(&mut self, id: &str, start: i64, tokens: u64) {
        let transcript = self.tmp.path().join(format!("{id}.transcript.jsonl"));
        self.turn(id, start + 1, tokens);
        let payload = json!({
            "hook_event_name": "UserPromptSubmit", "prompt": "hi",
            "transcript_path": transcript.to_string_lossy(),
        });
        let line = format!(
            "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
            crate::events::format_ts(at(start))
        );
        fs::write(self.dirs.events_dir().join(format!("{id}.jsonl")), line).unwrap();
        self.sessions.push(SessionRecord {
            id: id.to_owned(),
            state: SessionState::Ended,
            binding: Binding::Ticket("kiln-1".to_owned()),
            workspace: String::new(),
            cwd: String::new(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: at(start),
            last_event_at: None,
            ended_at: Some(at(start + 10)),
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
            account: None,
        });
    }

    /// Appends a request with a command and its result to the transcript of `id`.
    fn turn(&self, id: &str, secs: i64, tokens: u64) {
        let ts = crate::events::format_ts(at(secs));
        let lines = [
            json!({"type": "assistant", "timestamp": ts, "uuid": format!("a{secs}"),
                "requestId": format!("r{secs}"), "message": {
                    "id": format!("m{secs}"), "model": "claude-haiku-5-5", "role": "assistant",
                    "usage": {"input_tokens": 1, "output_tokens": tokens},
                    "content": [{"type": "tool_use", "id": format!("t{secs}"), "name": "Bash",
                        "input": {"command": "cargo test"}}]}}),
            json!({"type": "user", "timestamp": ts, "uuid": format!("u{secs}"), "message": {
                "role": "user", "content": [{"type": "tool_result",
                    "tool_use_id": format!("t{secs}"), "is_error": true,
                    "content": "boom in /home/me/x/y.rs"}]}}),
        ];
        let path = self.tmp.path().join(format!("{id}.transcript.jsonl"));
        let mut text = fs::read_to_string(&path).unwrap_or_default();
        for line in lines {
            text.push_str(&format!("{line}\n"));
        }
        fs::write(path, text).unwrap();
    }

    fn retro(&self) -> Retro<'_> {
        Retro::new(&self.ws, &self.dirs, &self.settings, &self.sessions)
    }

    fn calls(&self) -> usize {
        fs::read_to_string(self.tmp.path().join("args.txt")).map_or(0, |t| t.lines().count())
    }
}

#[test]
fn a_good_answer_is_recorded_once() {
    let mut w = World::new();
    w.session(A, 0, 500);
    w.session(B, 100, 5);
    w.replies(&answer(3.2, "cargo test"), 90);
    let run = w.retro().run(|| at(1000), || Some(80)).unwrap();
    assert_eq!((run.read.len(), run.waiting, run.stopped), (1, 0, None));
    let record = store::record(&w.ws, A).unwrap();
    assert_eq!(record.difficulty, Some(3.2));
    assert_eq!(record.ticket.as_deref(), Some("kiln-1"));
    assert_eq!(record.spent.calls, 1);
    assert_eq!(record.spent.cost_micros, 2000);
    assert_eq!(record.facts.commands[0].form, "cargo test");
    assert!(store::record(&w.ws, B).is_none(), "too small");
    let args = fs::read_to_string(w.tmp.path().join("args.txt")).unwrap();
    let flags = [
        "-p",
        "--strict-mcp-config",
        "--no-session-persistence",
        "haiku",
        "low",
    ];
    for flag in flags {
        assert!(args.contains(flag), "{flag} not in {args}");
    }
    // `cmd` keeps the quotes of an empty argument; `sh` prints nothing between the spaces.
    let empty = if cfg!(windows) { "\"\"" } else { "" };
    for pair in [
        format!("--tools {empty} --strict-mcp-config"),
        format!("--setting-sources {empty} --disable-slash-commands"),
    ] {
        assert!(args.contains(&pair), "{pair} not in {args}");
    }

    assert!(w.retro().waiting().is_empty());
    assert_eq!(w.calls(), 1);
    w.turn(A, 2, 600);
    assert_eq!(w.retro().waiting(), [A], "it doubled");
    let again = w.retro().read(A, at(2000)).unwrap();
    assert_eq!(again.spent.calls, 2);
    assert_eq!(store::add_up(&store::records(&w.ws)).sessions, 1);
}

#[test]
fn a_bad_answer_is_thrown_away_but_counted() {
    for (result, tokens) in [
        ("no idea".to_owned(), 90),
        (answer(1.0, "a made-up fact"), 90),
        (answer(1.0, "cargo test"), 601),
    ] {
        let mut w = World::new();
        w.session(A, 0, 500);
        w.replies(&result, tokens);
        let record = w.retro().read(A, at(1000)).unwrap();
        assert_eq!((record.difficulty, record.findings.len()), (None, 0));
        assert_eq!(record.spent.calls, 1);
        assert!(w.retro().waiting().is_empty());
    }
}

#[test]
fn nothing_is_recorded_when_nothing_was_answered() {
    let mut w = World::new();
    w.session(A, 0, 500);
    fs::write(w.tmp.path().join("reply.json"), "Please log in").unwrap();
    let run = w.retro().run(|| at(1000), || None).unwrap();
    assert!(run.stopped.is_some());
    assert_eq!((run.read.len(), run.waiting), (0, 1));
    assert!(store::record(&w.ws, A).is_none());
}

#[test]
fn a_ghost_session_is_due_below_the_limit_and_recorded_as_one() {
    let mut w = World::new();
    w.session(A, 0, 5);
    assert!(w.retro().waiting().is_empty());
    crate::events::append_line(
        &w.dirs.events_dir().join(format!("{A}.jsonl")),
        &crate::events::kiln_line(A, at(1), &crate::events::KilnEvent::SessionGhost),
    )
    .unwrap();
    assert_eq!(w.retro().waiting(), [A]);
    w.replies(&answer(1.0, "cargo test"), 90);
    assert!(w.retro().read(A, at(1000)).unwrap().ghost);
}

#[test]
fn the_limit_and_the_switch_hold_it_back() {
    let mut w = World::new();
    w.session(A, 0, 500);
    w.replies(&answer(1.0, "cargo test"), 90);
    let run = w.retro().run(|| at(1000), || Some(81)).unwrap();
    assert_eq!((run.read.len(), run.waiting), (0, 1));
    w.settings.retro.on = false;
    assert!(w.retro().run(|| at(1000), || None).is_err());
    assert!(w.retro().read(A, at(1000)).is_err());
    assert_eq!(w.calls(), 0);
}

#[test]
fn a_shared_conversation_is_cut_at_the_next_session() {
    let mut w = World::new();
    w.session(A, 0, 500);
    w.session(B, 100, 500);
    let shared = w.dirs.events_dir().join(format!("{A}.jsonl"));
    let session = |id| format!("\"session\":\"{id}\"");
    let line = fs::read_to_string(&shared)
        .unwrap()
        .replace(&session(A), &session(B));
    fs::write(w.dirs.events_dir().join(format!("{B}.jsonl")), line).unwrap();
    w.turn(A, 101, 500);
    let runs = |id| w.retro().input(id).unwrap().facts.commands[0].runs;
    assert_eq!((runs(A), runs(B)), (1, 1));
}
