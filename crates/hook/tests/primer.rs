//! Binary-level tests of the Primer the hook prints at `SessionStart`: valid JSON with the
//! escaped Primer, only for that event and only when the Primer file exists.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

struct Out {
    code: i32,
    stdout: String,
}

fn run(data: &Path, session: &str, payload: &str) -> Out {
    let mut child = Command::new(env!("CARGO_BIN_EXE_kiln-hook"))
        .env("KILN_SESSION", session)
        .env("KILN_DATA_DIR", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    Out {
        code: out.status.code().unwrap(),
        stdout: String::from_utf8(out.stdout).unwrap(),
    }
}

fn put_primer(data: &Path, session: &str, text: &str) {
    let dir = data.join("primers");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{session}.md")), text).unwrap();
}

const START: &str = r#"{"session_id":"c1","hook_event_name":"SessionStart","source":"startup"}"#;

/// At `let log = …`: The event is still recorded as before.
#[test]
fn session_start_prints_the_escaped_primer_as_additional_context() {
    let tmp = tempfile::tempdir().unwrap();
    let primer = "# Kiln Primer\n\nTicket **kiln-1**: say \"hi\"\r\n\ttab, back\\slash, é, 日本語, 🙂, \u{1}\n";
    put_primer(tmp.path(), "s-1", primer);
    let out = run(tmp.path(), "s-1", START);
    assert_eq!(out.code, 0);
    assert!(out.stdout.ends_with('\n'));
    assert_eq!(out.stdout.matches('\n').count(), 1, "one line");
    let v: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "SessionStart");
    assert_eq!(v["hookSpecificOutput"]["additionalContext"], primer);
    let log = fs::read_to_string(tmp.path().join("events").join("s-1.jsonl")).unwrap();
    assert!(log.contains("\"SessionStart\""));
}

#[test]
fn only_session_start_prints() {
    let tmp = tempfile::tempdir().unwrap();
    put_primer(tmp.path(), "s-1", "primer text");
    for payload in [
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"hello"}"#,
        r#"{"hook_event_name":"Stop"}"#,
        r#"{"hook_event_name":"SessionEnd","reason":"other"}"#,
        r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"echo \"hook_event_name\":\"SessionStart\""}}"#,
        "not json at all, SessionStart",
    ] {
        let out = run(tmp.path(), "s-1", payload);
        assert_eq!((out.code, out.stdout.as_str()), (0, ""), "{payload}");
    }
}

/// At `put_primer(tmp.path(), "s-2", "other");`: Another Session's Primer is not printed.
#[test]
fn a_missing_or_empty_primer_prints_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run(tmp.path(), "s-1", START);
    assert_eq!((out.code, out.stdout.as_str()), (0, ""));
    put_primer(tmp.path(), "s-1", "  \n");
    let out = run(tmp.path(), "s-1", START);
    assert_eq!((out.code, out.stdout.as_str()), (0, ""));
    put_primer(tmp.path(), "s-2", "other");
    let out = run(tmp.path(), "s-1", START);
    assert_eq!(out.stdout, "");
}

#[test]
fn spaced_json_is_recognised_and_invalid_utf8_primers_do_not_fail() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("primers");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("s-1.md"), b"ok \xff bytes").unwrap();
    let out = run(
        tmp.path(),
        "s-1",
        "{\n  \"hook_event_name\": \"SessionStart\"\n}\n",
    );
    assert_eq!(out.code, 0);
    let v: Value = serde_json::from_str(&out.stdout).unwrap();
    assert!(
        v["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .starts_with("ok ")
    );
}
