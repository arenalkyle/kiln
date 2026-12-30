#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::session::{Binding, workspace_key_of};
use kiln_core::{Dirs, Workspace};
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

fn seed(e: &Env) {
    let id = "0000aaaaaaaa00000001";
    let log = e.dirs.events_dir().join(format!("{id}.jsonl"));
    let ts = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let started = KilnEvent::SessionStarted {
        binding: Binding::Ticket("kiln-1".into()),
        workspace: workspace_key_of(&e.ws),
        cwd: "/w".into(),
        agent: "claude".into(),
        branch: Some("main".into()),
        pid: None,
        resumed_from: None,
    };
    append_line(&log, &kiln_line(id, ts, &started)).unwrap();
    for (sec, payload) in [
        (
            1,
            r#"{"hook_event_name":"UserPromptSubmit","prompt":"hello there"}"#,
        ),
        (
            2,
            r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"}}"#,
        ),
        (3, r#"{"hook_event_name":"SessionEnd","reason":"other"}"#),
    ] {
        let t = kiln_core::events::format_ts(ts + time::Duration::seconds(sec));
        let line =
            format!("{{\"v\":1,\"ts\":\"{t}\",\"session\":\"{id}\",\"payload\":{payload}}}\n");
        append_line(&log, &line).unwrap();
    }
    append_line(&log, "oops\n").unwrap();
}

fn json(o: &Output) -> serde_json::Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn list_show_events() {
    let e = env();
    seed(&e);
    let list = json(&kiln(&e, &["session", "list", "--json"]));
    let s = &list["sessions"][0];
    assert_eq!(s["id"], "0000aaaaaaaa00000001");
    assert_eq!(s["state"], "ended");
    assert_eq!(s["binding"]["kind"], "ticket");
    assert_eq!(s["binding"]["id"], "kiln-1");
    assert_eq!(s["events"], 3);
    assert_eq!(s["skipped_lines"], 1);
    assert_eq!(s["ended_at"], "2027-01-15T08:00:03Z");

    let show = json(&kiln(&e, &["session", "show", "0000aaaa", "--json"]));
    assert_eq!(show["summary"]["by_type"]["pre_tool"], 1);
    assert_eq!(show["summary"]["tools"]["Bash"], 1);
    assert_eq!(show["summary"]["first_prompt"], "hello there");
    assert_eq!(show["summary"]["log_lines_skipped"], 1);

    let events = json(&kiln(&e, &["session", "events", "0000aaaa", "--json"]));
    let types: Vec<_> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        ["session_started", "user_prompt", "pre_tool", "session_end"]
    );
    assert_eq!(events["events"][2]["tool"], "Bash");
    assert_eq!(events["events"][2]["summary"], "Bash ls");
    assert_eq!(events["skipped"], 1);

    for cmd in ["list", "show 0000aaaa", "events 0000aaaa"] {
        let args: Vec<&str> = ["session"].into_iter().chain(cmd.split(' ')).collect();
        let out = kiln(&e, &args);
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("kiln-1"));
    }
}

#[test]
fn unknown_session_exits_two() {
    let e = env();
    seed(&e);
    let out = kiln(&e, &["session", "show", "nope"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no Session matches"));
}

#[test]
fn empty_list() {
    let e = env();
    let list = json(&kiln(&e, &["session", "list", "--json"]));
    assert_eq!(list["sessions"].as_array().unwrap().len(), 0);
}

#[test]
fn script_candidates_as_json() {
    let e = env();
    seed(&e);
    let id = "0000aaaaaaaa00000001";
    let log = e.dirs.events_dir().join(format!("{id}.jsonl"));
    let payload = r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"npm run build -- --prod"}}"#;
    for sec in 10..13 {
        let line = format!(
            "{{\"v\":1,\"ts\":\"2027-01-15T08:00:{sec}Z\",\"session\":\"{id}\",\"payload\":{payload}}}\n"
        );
        append_line(&log, &line).unwrap();
    }
    let v = json(&kiln(
        &e,
        &["scripts", "candidates", "--session", "0000aa", "--json"],
    ));
    let c = &v["candidates"][0];
    assert_eq!(c["kind"], "repeated");
    assert_eq!(c["steps"][0]["preview"], "npm run build -- --prod");
    assert_eq!(c["occurrences"].as_array().unwrap().len(), 3);
}

/// At `let out = kiln(&e, &["cards", "resolve", id, …`: No terminal (an agent's shell): the command
/// is printed and nothing is saved.
#[test]
fn saving_a_script_needs_a_person_and_shows_the_whole_command() {
    let e = env();
    let command = format!("cargo nextest run --workspace {}", "-v ".repeat(600));
    let command = command.trim();
    let now = OffsetDateTime::now_utc();
    for id in ["0000bbbbbbbb00000001", "0000bbbbbbbb00000002"] {
        let log = e.dirs.events_dir().join(format!("{id}.jsonl"));
        let started = KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: workspace_key_of(&e.ws),
            cwd: "/w".into(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        };
        append_line(&log, &kiln_line(id, now, &started)).unwrap();
        let line = serde_json::json!({"v": 1, "ts": kiln_core::events::format_ts(now),
            "session": id, "payload": {"hook_event_name": "PostToolUse", "tool_name": "Bash",
            "tool_input": {"command": command}}});
        append_line(&log, &format!("{line}\n")).unwrap();
        let ended = KilnEvent::SessionEnded {
            reason: "exit".into(),
        };
        append_line(&log, &kiln_line(id, now, &ended)).unwrap();
    }
    let v = json(&kiln(&e, &["cards", "list", "--json"]));
    let card = v["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["meta"]["type"] == "script")
        .unwrap();
    let id = card["id"].as_str().unwrap();

    let show = kiln(&e, &["cards", "show", id]);
    assert!(String::from_utf8_lossy(&show.stdout).contains(&format!("  | {command}\n")));
    let shown = json(&kiln(&e, &["cards", "show", id, "--json"]));
    assert_eq!(shown["script"]["steps"][0]["text"], command);

    let out = kiln(&e, &["cards", "resolve", id, "save"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(command), "{err}");
    assert!(err.contains("nothing was saved"), "{err}");
    let scripts = e.ws.root().join("scripts");
    assert_eq!(std::fs::read_dir(&scripts).unwrap().count(), 0);

    let done = json(&kiln(&e, &["cards", "resolve", id, "dismiss", "--json"]));
    assert_eq!(done["resolved"]["option"], "dismiss");
}

#[test]
fn session_checks_shows_a_passing_and_a_failing_run() {
    let e = env();
    let config = e.ws.root().join(".kiln").join("config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[[checks]]\nmatch = \"just ci\"\nkind = \"test\"\n[[checks]]\nkind = \"x\"\n");
    std::fs::write(&config, text).unwrap();
    let id = "0000cccccccc00000001";
    let log = e.dirs.events_dir().join(format!("{id}.jsonl"));
    let now = OffsetDateTime::now_utc();
    let started = KilnEvent::SessionStarted {
        binding: Binding::Scratch,
        workspace: workspace_key_of(&e.ws),
        cwd: "/w".into(),
        agent: "claude".into(),
        branch: None,
        pid: None,
        resumed_from: None,
    };
    append_line(&log, &kiln_line(id, now, &started)).unwrap();
    for (name, command, extra) in [
        (
            "PostToolUse",
            "just ci",
            serde_json::json!({"tool_response": {"stdout": ""}}),
        ),
        (
            "PostToolUseFailure",
            "cargo test",
            serde_json::json!({"error": "Exit code 101\ntest result: FAILED. 2 passed; 1 failed;"}),
        ),
    ] {
        let mut payload = serde_json::json!({"hook_event_name": name, "tool_name": "Bash",
            "cwd": "/w", "tool_input": {"command": command}});
        for (k, v) in extra.as_object().unwrap() {
            payload[k] = v.clone();
        }
        let line = serde_json::json!({"v": 1, "ts": kiln_core::events::format_ts(now),
            "session": id, "payload": payload});
        append_line(&log, &format!("{line}\n")).unwrap();
    }
    let v = json(&kiln(&e, &["session", "checks", id, "--json"]));
    assert_eq!(v["checks"][0]["outcome"], "fail");
    assert_eq!(v["checks"][0]["counts"]["total"], 3);
    assert_eq!(v["checks"][1]["outcome"], "pass");
    assert_eq!(v["checks"][1]["command"], "just ci");
    assert_eq!(v["skipped_entries"].as_array().unwrap().len(), 1);
    let human = kiln(&e, &["session", "checks", id]);
    assert!(String::from_utf8_lossy(&human.stdout).contains("1/3 failed"));
}

#[test]
fn a_hidden_warning_is_listed_and_marked() {
    let e = env();
    seed(&e);
    let id = "0000aaaaaaaa00000001";
    let log = e.dirs.events_dir().join(format!("{id}.jsonl"));
    let ts = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let line = serde_json::json!({"v": 1, "ts": kiln_core::events::format_ts(ts), "session": id,
        "payload": {"hook_event_name": "PostToolUse", "tool_name": "Bash",
        "tool_input": {"command": "git -C x checkout . && rm -rf y"}}});
    append_line(&log, &format!("{line}\n")).unwrap();
    std::fs::create_dir_all(e.root.join("config")).unwrap();
    std::fs::write(
        e.dirs.settings_file(),
        "[hidden_warnings]\npatterns = [\"git checkout *\"]\n",
    )
    .unwrap();

    let v = json(&kiln(&e, &["session", "warnings", id, "--json"]));
    let hidden = |command: &str| {
        let all = v["warnings"].as_array().unwrap();
        let w = all.iter().find(|w| w["command"] == command).unwrap();
        w["hidden"].as_bool().unwrap()
    };
    assert!(hidden("git -C x checkout ."));
    assert!(!hidden("rm -rf y"));
    for args in [["session", "warnings", id], ["session", "card", id]] {
        let out = kiln(&e, &args);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("checkout .` (hidden)"), "{text}");
        assert!(!text.contains("rm -rf y` (hidden)"), "{text}");
    }
}

#[test]
fn session_card_says_what_the_log_says_and_never_runs_the_summary_command() {
    let e = env();
    seed(&e);
    let marker = e.root.join("summary-ran");
    let command = if cfg!(windows) {
        format!("cmd /c echo ran > \"{}\"", marker.display())
    } else {
        format!("touch \"{}\"", marker.display())
    };
    std::fs::create_dir_all(e.root.join("config")).unwrap();
    std::fs::write(
        e.dirs.settings_file(),
        format!("summary_command = '{command}'\n"),
    )
    .unwrap();
    let id = "0000aaaaaaaa00000001";
    let v = json(&kiln(&e, &["session", "card", id, "--json"]));
    assert_eq!(v["asked"], "hello there");
    assert_eq!(v["ticket"], "kiln-1");
    assert_eq!(v["state"], "ended");
    for absent in ["why", "doing", "permission", "finished", "plan", "changed"] {
        assert!(v.get(absent).is_none(), "{absent}: {v}");
    }
    let text = kiln(&e, &["session", "card", id]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("asked: hello there"));
    assert!(!marker.exists());
}

#[test]
fn kiln_has_no_catchup_command() {
    let e = env();
    let out = kiln(&e, &["catchup", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unrecognized subcommand"), "{stderr}");
}

#[test]
fn timeline_of_a_ticket_and_of_a_session() {
    let e = env();
    seed(&e);
    let all = json(&kiln(&e, &["timeline", "kiln-1", "--json"]));
    let kinds: Vec<_> = all["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["session_started", "prompt", "session_ended"]);
    let one = json(&kiln(&e, &["timeline", "--session", "0000aaaa", "--json"]));
    assert_eq!(one["entries"], all["entries"]);
    let text = kiln(&e, &["timeline", "kiln-1"]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("prompt: hello there"));
    assert_eq!(kiln(&e, &["timeline", "kiln-99"]).status.code(), Some(2));
    assert_eq!(kiln(&e, &["timeline"]).status.code(), Some(1));
}
