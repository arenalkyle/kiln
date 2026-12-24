//! The call, the answer's form, the records and the queue, with a fake `claude`.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use time::OffsetDateTime;

use super::score::{self, Input, Kind};
use super::store::{self, Retro, due};
use super::{CommandFacts, Facts, FileCount};
use crate::Dirs;
use crate::session::{Binding, SessionRecord, SessionState};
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
fn fake_claude(dir: &Path) -> PathBuf {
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
