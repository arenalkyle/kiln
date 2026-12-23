#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The hook, cut off from the Kiln the tests may run inside.
fn hook() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kiln-hook"));
    for var in [
        "KILN_SESSION",
        "KILN_WORKSPACE",
        "KILN_DATA_DIR",
        "KILN_CONFIG_DIR",
    ] {
        cmd.env_remove(var);
    }
    cmd
}

fn run_with(input: &[u8]) -> (i32, Vec<u8>, Vec<u8>) {
    let mut child = hook()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(input);
    }
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap(), out.stdout, out.stderr)
}

#[test]
fn empty_stdin_exits_zero_silently() {
    let (code, out, err) = run_with(b"");
    assert_eq!(code, 0);
    assert!(out.is_empty() && err.is_empty());
}

#[test]
fn garbage_stdin_exits_zero_silently() {
    let (code, out, err) = run_with(&[0xff, 0xfe, 0x00, b'{', b'"', 0x80]);
    assert_eq!(code, 0);
    assert!(out.is_empty() && err.is_empty());
}

#[test]
fn valid_json_exits_zero() {
    let (code, out, _) = run_with(br#"{"hook_event_name":"SessionStart"}"#);
    assert_eq!(code, 0);
    assert!(out.is_empty());
}

#[test]
fn stdin_that_never_closes_is_bounded() {
    let mut child = hook()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _held_open = child.stdin.take();
    let start = Instant::now();
    let status = child.wait().unwrap();
    assert!(status.success());
    assert!(start.elapsed() < Duration::from_secs(10));
}
