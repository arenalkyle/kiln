//! Binary-level tests of what the hook records. Every case must exit 0 within 3 seconds with
//! empty stdout, whatever it is fed.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kiln_core::events::{Entry, HookKind, read_log};

struct Run {
    code: i32,
    stdout: Vec<u8>,
    elapsed: Duration,
}

fn hook(env: &[(&str, &Path)], session: Option<&str>, input: &[u8]) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kiln-hook"));
    cmd.env_remove("KILN_SESSION")
        .env_remove("KILN_DATA_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    if let Some(s) = session {
        cmd.env("KILN_SESSION", s);
    }
    let start = Instant::now();
    let mut child = cmd.spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(input);
    }
    let out = child.wait_with_output().unwrap();
    Run {
        code: out.status.code().unwrap(),
        stdout: out.stdout,
        elapsed: start.elapsed(),
    }
}

fn assert_quiet(run: &Run) {
    assert_eq!(run.code, 0);
    assert!(run.stdout.is_empty());
    assert!(run.elapsed < Duration::from_secs(3), "{:?}", run.elapsed);
}

fn spool(data: &Path, session: &str) -> std::path::PathBuf {
    data.join("events").join(format!("{session}.jsonl"))
}

const STOP: &[u8] = br#"{"session_id":"x","hook_event_name":"Stop"}"#;

#[test]
fn missing_env_does_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert_quiet(&hook(&[], None, STOP));
    assert_quiet(&hook(&[("KILN_DATA_DIR", tmp.path())], None, STOP));
    assert_quiet(&hook(&[], Some("s1"), STOP));
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn unsafe_session_ids_do_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    for bad in ["../evil", "a/b", ""] {
        assert_quiet(&hook(&[("KILN_DATA_DIR", &data)], Some(bad), STOP));
    }
    assert!(!data.exists());
    assert!(!tmp.path().join("evil.jsonl").exists());
}

#[test]
fn empty_stdin_records_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert_quiet(&hook(&[("KILN_DATA_DIR", tmp.path())], Some("s1"), b""));
    assert!(!spool(tmp.path(), "s1").exists());
}

#[test]
fn garbage_is_kept_as_a_string() {
    let tmp = tempfile::tempdir().unwrap();
    let env = [("KILN_DATA_DIR", tmp.path())];
    assert_quiet(&hook(
        &env,
        Some("s1"),
        &[0xff, 0xfe, 0x00, b'{', b'"', 0x80],
    ));
    assert_quiet(&hook(&env, Some("s1"), b"{\"truncated\": "));
    assert_quiet(&hook(&env, Some("s1"), b"plain text\nwith lines"));
    let tail = read_log(&spool(tmp.path(), "s1")).unwrap();
    assert_eq!((tail.records.len(), tail.skipped), (3, 0));
    for rec in tail.records {
        let Entry::Hook(h) = rec.entry else { panic!() };
        assert_eq!(h.kind.name(), "unknown");
    }
}

#[test]
fn huge_stdin_is_bounded_and_marked() {
    let tmp = tempfile::tempdir().unwrap();
    let mut big = b"{\"prompt\":\"".to_vec();
    big.resize(5 * 1024 * 1024, b'a');
    assert_quiet(&hook(&[("KILN_DATA_DIR", tmp.path())], Some("s1"), &big));
    let text = fs::read_to_string(spool(tmp.path(), "s1")).unwrap();
    assert!(text.len() < 1024, "{}", text.len());
    assert_eq!(read_log(&spool(tmp.path(), "s1")).unwrap().records.len(), 1);
}

#[test]
fn stdin_that_never_closes_is_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kiln-hook"))
        .env("KILN_SESSION", "s1")
        .env("KILN_DATA_DIR", tmp.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _held_open = child.stdin.take();
    let start = Instant::now();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn unwritable_data_dir_still_exits_zero() {
    let tmp = tempfile::tempdir().unwrap();
    let blocker = tmp.path().join("file");
    fs::write(&blocker, "x").unwrap();
    assert_quiet(&hook(&[("KILN_DATA_DIR", &blocker)], Some("s1"), STOP));
}

/// Printing anything for these two would answer Claude Code's own prompt or add to the turn.
#[test]
fn failed_calls_and_permission_requests_are_recorded_quietly() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["PostToolUseFailure", "PermissionRequest"] {
        let payload = format!(
            r#"{{"hook_event_name":"{name}","tool_name":"Bash","tool_input":{{"command":"ls"}},"error":"Exit code 1","is_interrupt":false}}"#
        );
        let env = [("KILN_DATA_DIR", tmp.path())];
        assert_quiet(&hook(&env, Some("s1"), payload.as_bytes()));
    }
    let tail = read_log(&spool(tmp.path(), "s1")).unwrap();
    let kinds: Vec<&str> = tail
        .records
        .iter()
        .filter_map(|r| match &r.entry {
            Entry::Hook(h) => Some(h.kind.name()),
            Entry::Kiln(_) => None,
        })
        .collect();
    assert_eq!(kinds, ["tool_failed", "permission_ask"]);
}

#[test]
fn a_valid_payload_appends_exactly_one_line() {
    let tmp = tempfile::tempdir().unwrap();
    let payload = br#"{"session_id":"abc","transcript_path":"/t.jsonl","cwd":"/w","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"echo \"hi\"\nls"}}"#;
    assert_quiet(&hook(&[("KILN_DATA_DIR", tmp.path())], Some("s1"), payload));
    let text = fs::read_to_string(spool(tmp.path(), "s1")).unwrap();
    assert_eq!(text.matches('\n').count(), 1);
    assert!(text.ends_with('\n'));
    let tail = read_log(&spool(tmp.path(), "s1")).unwrap();
    assert_eq!(tail.skipped, 0);
    let rec = &tail.records[0];
    assert_eq!(rec.session, "s1");
    let Entry::Hook(h) = &rec.entry else { panic!() };
    let HookKind::PreTool { tool, input } = &h.kind else {
        panic!("{h:?}")
    };
    assert_eq!(tool, "Bash");
    assert_eq!(input["command"], "echo \"hi\"\nls");
    // The timestamp is current.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!((now - rec.ts.unix_timestamp()).abs() < 30);
}

#[test]
fn pretty_printed_payloads_stay_on_one_line() {
    let tmp = tempfile::tempdir().unwrap();
    let payload = b"{\n  \"hook_event_name\": \"UserPromptSubmit\",\n  \"prompt\": \"a b\"\n}\n";
    assert_quiet(&hook(&[("KILN_DATA_DIR", tmp.path())], Some("s1"), payload));
    let tail = read_log(&spool(tmp.path(), "s1")).unwrap();
    let Entry::Hook(h) = &tail.records[0].entry else {
        panic!()
    };
    assert_eq!(h.kind, HookKind::UserPrompt { text: "a b".into() });
}

#[test]
fn twenty_concurrent_hooks_write_twenty_intact_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().to_path_buf();
    let handles: Vec<_> = (0..20)
        .map(|i| {
            let data = data.clone();
            std::thread::spawn(move || {
                let text = "x".repeat(2000 + i * 100);
                let payload =
                    format!(r#"{{"hook_event_name":"UserPromptSubmit","prompt":"n{i}-{text}"}}"#);
                let run = hook(&[("KILN_DATA_DIR", &data)], Some("s1"), payload.as_bytes());
                assert_quiet(&run);
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let tail = read_log(&spool(tmp.path(), "s1")).unwrap();
    assert_eq!((tail.records.len(), tail.skipped), (20, 0));
    let mut seen: Vec<usize> = tail
        .records
        .iter()
        .map(|r| {
            let Entry::Hook(h) = &r.entry else { panic!() };
            let HookKind::UserPrompt { text } = &h.kind else {
                panic!()
            };
            let (n, rest) = text[1..].split_once('-').unwrap();
            assert!(rest.chars().all(|c| c == 'x'));
            n.parse().unwrap()
        })
        .collect();
    seen.sort_unstable();
    assert_eq!(seen, (0..20).collect::<Vec<_>>());
}
