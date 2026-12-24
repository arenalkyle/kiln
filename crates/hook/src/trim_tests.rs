//! Tests of [`super`].
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};

use super::*;

fn payload(command: &str, stdout: &str, stderr: &str) -> Vec<u8> {
    json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "tool_response": {
            "stdout": stdout, "stderr": stderr, "interrupted": false, "isImage": false,
        },
    })
    .to_string()
    .into_bytes()
}

/// The `updatedToolOutput` the hook answers with.
fn replaced(data: &Path, limit: usize, input: &[u8]) -> Option<Json> {
    let out: Json = serde_json::from_str(&run(data, "s1", limit, input)?).unwrap();
    assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PostToolUse");
    Some(out["hookSpecificOutput"]["updatedToolOutput"].clone())
}

fn numbered(lines: usize) -> String {
    (1..=lines).map(|n| format!("line {n}\n")).collect()
}

#[test]
fn commands_are_told_apart() {
    for reading in [
        "cat a.rs",
        "sed -n '1,500p' a.rs",
        "head -500 a.rs",
        "grep -rn foo .",
        "rg foo",
        "cd x && cat a.rs",
        "cd x; rtk grep foo src",
        "rtk read a.rs",
        "rtk proxy cat a.rs",
        "cat a.rs | sort | uniq",
        "cargo tree | grep serde",
        "echo '=== a' && cat a.rs && cat b.rs",
        "LC_ALL=C /usr/bin/grep foo a",
        "Get-Content a.rs",
        "grep 'a|b && cargo' file",
    ] {
        assert_eq!(kind(reading), Kind::Reading, "{reading}");
    }
    for other in [
        "cargo nextest run",
        "rtk cargo build",
        "cd x && cargo build 2>&1",
        "cargo build 2>&1 | head -100",
        "cargo build; cat a.rs",
        "sed -i s/a/b/ a.rs",
        "git log",
        "cd x",
        "",
    ] {
        assert_eq!(kind(other), Kind::Other, "{other}");
    }
}

#[test]
fn a_short_result_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let input = payload("cargo build", "ok\n", "");
    assert_eq!(replaced(dir.path(), 8000, &input), None);
    assert!(!dir.path().join("output").exists());
}

#[test]
fn reading_shows_the_first_whole_lines_and_where_the_rest_is() {
    let dir = tempfile::tempdir().unwrap();
    let text = numbered(1000);
    let out = replaced(dir.path(), 2000, &payload("cd x && cat a", &text, "warn")).unwrap();
    let shown = out["stdout"].as_str().unwrap();
    assert!(shown.chars().count() <= 2000, "{}", shown.len());
    assert_eq!(out["stderr"], "warn");
    let saved = dir.path().join("output").join("s1").join("1.txt");
    assert_eq!(fs::read_to_string(&saved).unwrap(), text);
    let (body, mark) = shown.rsplit_once('\n').unwrap();
    let count = body.lines().count();
    assert!(text.starts_with(body));
    assert_eq!(
        mark,
        format!(
            "[Kiln: lines 1 to {count} of 1000 shown. The rest: {}]",
            saved.display()
        )
    );
}

#[test]
fn a_failing_test_run_keeps_every_failure() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines: Vec<String> = (0..3000)
        .map(|n| format!("        PASS [   0.010s] app tests::handles_error_{n}"))
        .collect();
    for at in [100, 900, 1500, 2200, 2900] {
        lines[at] = format!("        FAIL [   0.010s] app tests::case_{at}");
        lines[at + 1] = "thread 'x' panicked at src/a.rs:1:1:".into();
        lines[at + 2] = format!("assertion failed: value {at}");
    }
    lines.push("     Summary 3000 tests run: 2995 passed, 5 failed".into());
    let input = payload("cargo nextest run 2>&1", &lines.join("\n"), "");
    let out = replaced(dir.path(), 8000, &input).unwrap();
    let shown = out["stdout"].as_str().unwrap();
    assert!(shown.chars().count() <= 8000, "{}", shown.len());
    for at in [100, 900, 1500, 2200, 2900] {
        assert!(shown.contains(&format!("tests::case_{at}\n")), "{at}");
        assert!(shown.contains(&format!("value {at}\n")), "{at}");
    }
    assert!(shown.contains("Summary 3000 tests run"));
    assert!(shown.contains("handles_error_0\n") && shown.contains("lines left out]"));
    assert!(!shown.contains("did not fit"));
    let kept = shown.lines().filter(|l| !l.starts_with("[Kiln")).count();
    let left: usize = shown
        .lines()
        .filter_map(|l| l.strip_prefix("[Kiln: ")?.strip_suffix(" lines left out]"))
        .map(|n| n.parse::<usize>().unwrap())
        .sum();
    assert_eq!(kept + left, lines.len());
}

#[test]
fn failures_that_do_not_fit_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let text = "error: bad thing happened here\n".repeat(2000);
    let out = replaced(dir.path(), 2000, &payload("make", &text, "")).unwrap();
    let shown = out["stdout"].as_str().unwrap();
    assert!(shown.chars().count() <= 2000);
    assert!(shown.contains("lines that look like failures did not fit."));
}

#[test]
fn a_cut_never_splits_a_character() {
    let dir = tempfile::tempdir().unwrap();
    for command in ["cat a", "make"] {
        let text = "é€😀".repeat(5000);
        let out = replaced(dir.path(), 1000, &payload(command, &text, "")).unwrap();
        let shown = out["stdout"].as_str().unwrap();
        assert!(shown.contains("é€😀") && !shown.contains('\u{fffd}'));
        assert!(shown.chars().count() <= 1000, "{command}");
    }
}

#[test]
fn one_line_of_a_megabyte_is_cut_and_marked() {
    let dir = tempfile::tempdir().unwrap();
    let text = "x".repeat(1024 * 1024);
    let out = replaced(dir.path(), 8000, &payload("cat a", &text, "")).unwrap();
    let shown = out["stdout"].as_str().unwrap();
    assert!(shown.chars().count() <= 8000);
    assert!(shown.contains("characters left out of this line]"));
}

#[test]
fn long_stderr_is_trimmed_and_saved_too() {
    let dir = tempfile::tempdir().unwrap();
    let out = replaced(dir.path(), 2000, &payload("make", "done", &numbered(1000))).unwrap();
    assert_eq!(out["stdout"], "done");
    assert!(out["stderr"].as_str().unwrap().chars().count() <= 1000);
    let saved = fs::read_to_string(dir.path().join("output/s1/1.txt")).unwrap();
    assert!(saved.starts_with("done\n[stderr]\nline 1\n"));
}

#[test]
fn binary_and_image_output_and_other_events_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let binary = "a\0b\n".repeat(5000);
    assert_eq!(
        replaced(dir.path(), 1000, &payload("cat a", &binary, "")),
        None
    );
    let long = numbered(5000);
    for (key, value) in [
        ("hook_event_name", json!("PostToolUseFailure")),
        ("tool_name", json!("Read")),
    ] {
        let mut v: Json = serde_json::from_slice(&payload("cat a", &long, "")).unwrap();
        v[key] = value;
        assert_eq!(
            replaced(dir.path(), 1000, v.to_string().as_bytes()),
            None,
            "{key}"
        );
    }
    let mut v: Json = serde_json::from_slice(&payload("cat a", &long, "")).unwrap();
    v["tool_response"]["isImage"] = json!(true);
    assert_eq!(replaced(dir.path(), 1000, v.to_string().as_bytes()), None);
    assert_eq!(replaced(dir.path(), 1000, b"PostToolUse not json"), None);
}

#[test]
fn reading_a_saved_output_is_never_trimmed() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("Kiln");
    let long = numbered(5000);
    for command in [
        format!(
            "cat \"{}\"",
            data.join("output").join("s0").join("1.txt").display()
        ),
        "rtk grep foo /c/x/Kiln/output/s1/2.txt".to_owned(),
    ] {
        assert_eq!(replaced(&data, 1000, &payload(&command, &long, "")), None);
    }
}

#[test]
fn claude_codes_own_saved_output_is_read_in_full() {
    let dir = tempfile::tempdir().unwrap();
    let full = format!("{}error: the last line", numbered(4000));
    let persisted = dir.path().join("persisted.txt");
    fs::write(&persisted, &full).unwrap();
    let mut v: Json = serde_json::from_slice(&payload("make", "line 1\n", "")).unwrap();
    v["tool_response"]["persistedOutputPath"] = json!(persisted);
    let out = replaced(dir.path(), 8000, v.to_string().as_bytes()).unwrap();
    assert!(
        out["stdout"]
            .as_str()
            .unwrap()
            .contains("error: the last line")
    );
    v["tool_response"]["persistedOutputPath"] = json!(dir.path().join("gone"));
    assert_eq!(replaced(dir.path(), 8000, v.to_string().as_bytes()), None);
}

#[test]
fn saved_outputs_are_numbered_and_a_failed_write_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let input = payload("cat a", &numbered(1000), "");
    for n in 1..=2 {
        assert!(replaced(dir.path(), 1000, &input).is_some());
        assert!(dir.path().join(format!("output/s1/{n}.txt")).is_file());
    }
    let full = tempfile::tempdir().unwrap();
    fs::write(full.path().join("output"), "in the way").unwrap();
    assert_eq!(replaced(full.path(), 1000, &input), None);
}

#[test]
fn five_megabytes_take_under_200_ms() {
    let dir = tempfile::tempdir().unwrap();
    let text = "   Compiling something v1.0.0 (a path here)\n".repeat(120_000);
    assert!(text.len() > 5 * 1024 * 1024);
    let input = payload("cargo build", &text, "");
    let start = Instant::now();
    assert!(run(dir.path(), "s1", 8000, &input).is_some());
    let took = start.elapsed();
    let allowed = if cfg!(debug_assertions) { 2000 } else { 200 };
    assert!(took < Duration::from_millis(allowed), "{took:?}");
}
