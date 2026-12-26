#![allow(clippy::unwrap_used)]

use std::process::Command;

use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::settings::{Account, Settings};
use kiln_core::{Dirs, Workspace};
use time::{Duration, OffsetDateTime, Time};

fn assistant(ts: OffsetDateTime, id: &str, out: u64) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{}","requestId":"r-{id}","message":{{"id":"{id}","role":"assistant","usage":{{"input_tokens":100,"cache_read_input_tokens":1000,"output_tokens":{out}}}}}}}"#,
        format_ts(ts)
    )
}

/// At `let midnight = now.replace_time(Time::MIDNIGHT);`: "Today" starts at midnight UTC: a run
/// just after it must not date a message yesterday.
///
/// At `let transcript = root.join("t.jsonl");`: A transcript with one message streamed twice and
/// one more.
///
/// At `assert_eq!(run()["total"]["week"]["total"], 2212);`: A second run reads the cache and does
/// not count again.
///
/// At `std::fs::create_dir_all(dirs.statusline_dir()).unw …`: What Claude Code reported to the
/// statusline wins, as in the Ticker.
#[test]
fn usage_sums_a_sessions_transcript_once_and_caches_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let now = OffsetDateTime::now_utc();

    let midnight = now.replace_time(Time::MIDNIGHT);
    let transcript = root.join("t.jsonl");
    let lines = [
        assistant((now - Duration::minutes(10)).max(midnight), "m1", 5),
        assistant((now - Duration::minutes(10)).max(midnight), "m1", 5),
        assistant((now - Duration::minutes(5)).max(midnight), "m2", 7),
    ];
    std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();

    let id = "0000aaaaaaaa00000001";
    let log = dirs.events_dir().join(format!("{id}.jsonl"));
    let started = KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: workspace_key_of(&ws),
        cwd: "/w".into(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    append_line(&log, &kiln_line(id, now - Duration::minutes(20), &started)).unwrap();
    let payload = serde_json::json!({
        "hook_event_name": "UserPromptSubmit", "prompt": "hi",
        "transcript_path": transcript.to_string_lossy(),
    });
    let line = format!(
        "{{\"v\":1,\"ts\":\"{}\",\"session\":\"{id}\",\"payload\":{payload}}}\n",
        format_ts(now - Duration::minutes(19))
    );
    append_line(&log, &line).unwrap();

    let run = || {
        let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
            .args(["usage", "--json", "--workspace"])
            .arg(ws.root())
            .env("KILN_CONFIG_DIR", root.join("config"))
            .env("KILN_DATA_DIR", root.join("data"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let v = run();
    assert_eq!(v["total"]["week"]["total"], 2212);
    assert_eq!(v["total"]["window"]["output"], 12);
    assert_eq!(v["total"]["window"]["cache_read"], 2000);
    assert_eq!(v["sessions"][0]["session"], id);
    assert_eq!(v["sessions"][0]["week"]["input"], 200);
    assert_eq!(v["models"]["unknown"]["week"]["total"], 2212);
    assert_eq!(v["sessions"][0]["models"]["unknown"]["week"]["total"], 2212);
    assert!(v["total"]["week"]["efficiency"].as_f64().unwrap() > 0.9);
    assert!(v["window"]["start"].is_string());
    assert!(dirs.usage_file().is_file());
    assert_eq!(run()["total"]["week"]["total"], 2212);
    assert_eq!(run()["summary"], "today 2.2k \u{b7} 7d 2.2k");

    std::fs::create_dir_all(dirs.statusline_dir()).unwrap();
    let snapshot = format!(
        r#"{{"v":1,"ts":"{}","session":"{id}","payload":{{"rate_limits":{{"seven_day":{{"used_percentage":41.2}}}}}}}}"#,
        format_ts(now)
    );
    std::fs::write(dirs.statusline_dir().join(format!("{id}.json")), snapshot).unwrap();
    let v = run();
    assert_eq!(v["summary"], "7d 41%");
    assert_eq!(v["limits"]["seven_day"]["used_percentage"], 41);
    assert!(v["limits"]["five_hour"].is_null());
    assert_eq!(v["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(v["accounts"][0]["total"], v["total"]);
}

#[test]
fn usage_has_a_part_per_account_and_takes_account() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let now = OffsetDateTime::now_utc();
    let settings = Settings {
        accounts: vec![Account {
            id: "work".into(),
            name: "Work".into(),
            colour: String::new(),
            dir: None,
            extra: Default::default(),
        }],
        ..Settings::default()
    };
    settings.save_to(&dirs).unwrap();

    std::fs::create_dir_all(dirs.statusline_dir()).unwrap();
    for (id, account, used) in [("0000a", None, 10), ("0000b", Some("work"), 70)] {
        let log = dirs.events_dir().join(format!("{id}.jsonl"));
        let started = KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: workspace_key_of(&ws),
            cwd: "/w".into(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        };
        append_line(&log, &kiln_line(id, now, &started)).unwrap();
        if let Some(account) = account {
            let event = KilnEvent::SessionAccount {
                account: account.into(),
            };
            append_line(&log, &kiln_line(id, now, &event)).unwrap();
        }
        let snapshot = format!(
            r#"{{"v":1,"ts":"{}","session":"{id}","payload":{{"rate_limits":{{"five_hour":{{"used_percentage":{used}}}}}}}}}"#,
            format_ts(now)
        );
        std::fs::write(dirs.statusline_dir().join(format!("{id}.json")), snapshot).unwrap();
    }

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_kiln"))
            .arg("usage")
            .args(args)
            .arg("--workspace")
            .arg(ws.root())
            .env("KILN_CONFIG_DIR", root.join("config"))
            .env("KILN_DATA_DIR", root.join("data"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .output()
            .unwrap()
    };
    let json =
        |args: &[&str]| serde_json::from_slice::<serde_json::Value>(&run(args).stdout).unwrap();
    let used = |v: &serde_json::Value| v["limits"]["five_hour"]["used_percentage"].clone();
    let all = json(&["--json"]);
    assert_eq!(used(&all), 10);
    assert_eq!(all["accounts"][0]["name"], "Main account");
    assert_eq!(all["accounts"][1]["id"], "work");
    assert_eq!(used(&all["accounts"][1]), 70);
    assert_eq!(used(&json(&["--account", "Work", "--json"])), 70);
    assert_eq!(used(&json(&["--account", "first", "--json"])), 10);
    let text = String::from_utf8(run(&[]).stdout).unwrap();
    assert!(
        text.contains("Main account") && text.contains("Work"),
        "{text}"
    );
    assert!(!run(&["--account", "nobody"]).status.success());
}

#[test]
fn a_cleared_conversation_shows_no_clock_or_context_until_a_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let now = OffsetDateTime::now_utc();

    let id = "0000aaaaaaaa00000001";
    let log = dirs.events_dir().join(format!("{id}.jsonl"));
    let started = KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: workspace_key_of(&ws),
        cwd: "/w".into(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    append_line(&log, &kiln_line(id, now - Duration::minutes(20), &started)).unwrap();
    let hook = |minutes: i64, payload: &str| {
        let ts = format_ts(now - Duration::minutes(minutes));
        let line = format!(r#"{{"v":1,"ts":"{ts}","session":"{id}","payload":{payload}}}"#);
        append_line(&log, &format!("{line}\n")).unwrap();
    };
    std::fs::create_dir_all(dirs.statusline_dir()).unwrap();
    let snapshot = format!(
        r#"{{"v":1,"ts":"{}","session":"{id}","payload":{{"context_window":{{"used_percentage":60}}}}}}"#,
        format_ts(now)
    );
    std::fs::write(dirs.statusline_dir().join(format!("{id}.json")), snapshot).unwrap();
    let show = || {
        let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
            .args(["session", "card", id, "--json", "--workspace"])
            .arg(ws.root())
            .env("KILN_CONFIG_DIR", root.join("config"))
            .env("KILN_DATA_DIR", root.join("data"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };

    hook(
        15,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#,
    );
    hook(14, r#"{"hook_event_name":"Stop"}"#);
    let v = show();
    assert_eq!(v["context_percentage"], 60, "{v}");
    assert!(!v["clock"].is_null(), "{v}");

    hook(10, r#"{"hook_event_name":"SessionStart","source":"clear"}"#);
    let v = show();
    assert!(v["context_percentage"].is_null(), "{v}");
    assert!(v["clock"].is_null(), "{v}");

    hook(
        5,
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"again"}"#,
    );
    let v = show();
    assert_eq!(v["context_percentage"], 60, "{v}");
    assert!(!v["clock"].is_null(), "{v}");
}

/// At `let id = "0000aaaaaaaa00000001";`: A record from another computer.
#[test]
fn usage_of_a_ticket_and_of_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    std::fs::create_dir_all(ws.usage_dir()).unwrap();
    let id = "0000aaaaaaaa00000001";
    std::fs::write(
        ws.usage_dir().join(format!("{id}.json")),
        r#"{"v":1,"session":"0000aaaaaaaa00000001","ticket":"kiln-1","models":{"m":{"input":1,"output":2,"cache_write":3,"cache_read":4}}}"#,
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_kiln"))
            .args(args)
            .arg("--workspace")
            .arg(ws.root())
            .env("KILN_CONFIG_DIR", root.join("config"))
            .env("KILN_DATA_DIR", root.join("data"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .output()
            .unwrap()
    };
    let json = |args: &[&str]| {
        let out = run(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    assert!(run(&["create", "A ticket"]).status.success());
    let v = json(&["usage", "--ticket", "kiln-1", "--json"]);
    assert_eq!(v["total"]["total"], 10);
    assert_eq!(v["models"]["m"]["cache_creation"], 3);
    assert_eq!((&v["sessions"], &v["unrecorded"]), (&1.into(), &0.into()));
    let v = json(&["usage", "--session", id, "--json"]);
    assert_eq!(v["total"]["output"], 2);
    let missing = run(&["usage", "--session", "0000ffff"]);
    assert_eq!(missing.status.code(), Some(2));
}

#[test]
fn kiln_usage_says_the_shown_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
            .arg("usage")
            .args(args)
            .arg("--workspace")
            .arg(ws.root())
            .env("KILN_CONFIG_DIR", root.join("config"))
            .env("KILN_DATA_DIR", root.join("data"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let mut settings = Settings {
        first_account_name: "Home".into(),
        ..Settings::default()
    };
    settings.save_to(&dirs).unwrap();
    assert_eq!(run(&["--json"])["accounts"][0]["name"], "Home");
    assert!(run(&["--account", "Home", "--json"])["total"].is_object());
    settings.first_account_name = String::new();
    settings.save_to(&dirs).unwrap();
    assert_eq!(run(&["--json"])["accounts"][0]["name"], "Main account");
}

#[test]
fn a_further_accounts_terminal_keeps_the_first_account() {
    for own_dir in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(root.join("config"), root.join("data"));
        let dir = own_dir.then(|| root.join("work"));
        let work = dir
            .clone()
            .unwrap_or_else(|| root.join("data").join("accounts").join("work"));
        for (folder, name, email) in [
            (root.join("home"), "Me", "me@home"),
            (work.clone(), "Boss", "boss@work"),
        ] {
            std::fs::create_dir_all(&folder).unwrap();
            let profile = serde_json::json!({
                "oauthAccount": {"displayName": name, "emailAddress": email}
            });
            std::fs::write(folder.join(".claude.json"), profile.to_string()).unwrap();
        }
        Settings {
            accounts: vec![Account {
                id: "work".into(),
                dir,
                ..Account::default()
            }],
            ..Settings::default()
        }
        .save_to(&dirs)
        .unwrap();
        let run = |args: &[&str]| {
            let out = Command::new(env!("CARGO_BIN_EXE_kiln"))
                .arg("usage")
                .args(args)
                .arg("--workspace")
                .arg(ws.root())
                .env("KILN_CONFIG_DIR", root.join("config"))
                .env("KILN_DATA_DIR", root.join("data"))
                .env("HOME", root.join("home"))
                .env("USERPROFILE", root.join("home"))
                .env("CLAUDE_CONFIG_DIR", &work)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
        };
        let all = run(&["--json"]);
        assert_eq!(all["accounts"][0]["name"], "Me", "own dir: {own_dir}");
        assert_eq!(all["accounts"][1]["name"], "Boss", "own dir: {own_dir}");
        assert_eq!(
            run(&["--account", "Me", "--json"])["total"],
            run(&["--account", "first", "--json"])["total"]
        );
    }
}

#[test]
fn an_ambiguous_account_name_lists_the_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let account = |id: &str, name: &str| Account {
        id: id.into(),
        name: name.into(),
        colour: "teal".into(),
        dir: None,
        extra: Default::default(),
    };
    Settings {
        accounts: vec![
            account("one", "Work"),
            account("two", "Work"),
            account("three", "one"),
        ],
        ..Settings::default()
    }
    .save_to(&dirs)
    .unwrap();
    let run = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_kiln"))
            .args(["usage", "--account", name, "--json"])
            .arg("--workspace")
            .arg(ws.root())
            .env("KILN_CONFIG_DIR", root.join("config"))
            .env("KILN_DATA_DIR", root.join("data"))
            .env("CLAUDE_CONFIG_DIR", root.join("claude"))
            .output()
            .unwrap()
    };
    let out = run("Work");
    let error = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1), "{error}");
    for id in ["`one`", "`two`"] {
        assert!(error.contains(id), "{error}");
    }
    for id in ["one", "two"] {
        let out = run(id);
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{id}: {error}");
    }
}
