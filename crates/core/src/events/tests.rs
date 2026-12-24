#![allow(clippy::unwrap_used)]

use super::*;

/// A spool line as `kiln-hook` writes it.
fn hook_line(payload: &str) -> String {
    format!(
        "{{\"v\":1,\"ts\":\"2026-12-21T10:00:00.250Z\",\"session\":\"s1\",\"payload\":{payload}}}"
    )
}

fn hook(payload: &str) -> HookEvent {
    match parse_line(&hook_line(payload)).unwrap().entry {
        Entry::Hook(h) => h,
        other => panic!("not a hook event: {other:?}"),
    }
}

const BASE: &str = r#""session_id":"abc-123","transcript_path":"/home/u/.claude/projects/p/abc.jsonl","cwd":"/work/repo""#;

#[test]
fn session_start() {
    let h = hook(&format!(
        r#"{{{BASE},"hook_event_name":"SessionStart","source":"startup"}}"#
    ));
    assert_eq!(
        h.kind,
        HookKind::SessionStart {
            source: Some("startup".into())
        }
    );
    assert!(!h.subagent);
    assert_eq!(h.raw["session_id"], "abc-123");
}

#[test]
fn user_prompt() {
    let h = hook(&format!(
        r#"{{{BASE},"hook_event_name":"UserPromptSubmit","prompt":"fix UX-12 \"now\"\nplease"}}"#
    ));
    assert_eq!(
        h.kind,
        HookKind::UserPrompt {
            text: "fix UX-12 \"now\"\nplease".into()
        }
    );
}

#[test]
fn pre_and_post_tool() {
    let pre = hook(&format!(
        r#"{{{BASE},"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{{"command":"cargo test","description":"run"}}}}"#
    ));
    let HookKind::PreTool { tool, input } = &pre.kind else {
        panic!("{pre:?}")
    };
    assert_eq!(tool, "Bash");
    assert_eq!(input["command"], "cargo test");
    assert_eq!(pre.kind.tool(), Some("Bash"));
    assert_eq!(pre.headline(), "Bash cargo test");

    let post = hook(&format!(
        r#"{{{BASE},"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{{"command":"ls"}},"tool_response":{{"stdout":"a\nb","stderr":"","interrupted":false}}}}"#
    ));
    let HookKind::PostTool { response, .. } = &post.kind else {
        panic!("{post:?}")
    };
    assert_eq!(response.as_deref(), Some("a\nb"));

    let read = hook(&format!(
        r#"{{{BASE},"hook_event_name":"PostToolUse","tool_name":"Read","tool_input":{{"file_path":"/x/y.rs"}},"tool_response":{{"type":"text","file":{{"filePath":"/x/y.rs"}}}}}}"#
    ));
    let HookKind::PostTool { response, .. } = &read.kind else {
        panic!("{read:?}")
    };
    assert!(response.as_deref().unwrap().contains("filePath"));
}

#[test]
fn long_responses_are_truncated() {
    let long = "x".repeat(1000);
    let h = hook(&format!(
        r#"{{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_response":"{long}"}}"#
    ));
    let HookKind::PostTool { response, .. } = h.kind else {
        panic!()
    };
    assert_eq!(response.unwrap().chars().count(), SUMMARY_CHARS + 1);
}

#[test]
fn notification_stop_and_end() {
    let n = hook(&format!(
        r#"{{{BASE},"hook_event_name":"Notification","message":"Claude needs your permission to use Bash"}}"#
    ));
    assert_eq!(
        n.kind,
        HookKind::Notification {
            message: Some("Claude needs your permission to use Bash".into())
        }
    );
    assert_eq!(
        hook(r#"{"hook_event_name":"Stop","stop_hook_active":false}"#).kind,
        HookKind::Stop
    );
    let end = hook(r#"{"hook_event_name":"SessionEnd","reason":"prompt_input_exit"}"#);
    assert_eq!(
        end.kind,
        HookKind::SessionEnd {
            reason: Some("prompt_input_exit".into())
        }
    );
}

#[test]
fn subagent_events_are_tagged() {
    let stop = hook(r#"{"hook_event_name":"SubagentStop"}"#);
    assert_eq!(stop.kind, HookKind::SubagentStop);
    assert!(stop.subagent);
    let tool = hook(
        r#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{},"agent_id":"a1","agent_type":"Explore"}"#,
    );
    assert!(tool.subagent);
    let main = hook(r#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{}}"#);
    assert!(!main.subagent);
}

#[test]
fn unknown_and_non_object_payloads() {
    let h = hook(r#"{"hook_event_name":"PreCompact","trigger":"auto"}"#);
    assert_eq!(
        h.kind,
        HookKind::Unknown {
            name: "PreCompact".into()
        }
    );
    let h = hook(r#"{"no":"name"}"#);
    assert_eq!(
        h.kind,
        HookKind::Unknown {
            name: String::new()
        }
    );
    let h = hook(r#""not json at all""#);
    assert_eq!(h.kind.name(), "unknown");
    assert_eq!(h.raw["text"], "not json at all");
}

#[test]
fn timestamps_parse() {
    let r = parse_line(&hook_line("{}")).unwrap();
    assert_eq!(format_ts(r.ts), "2026-12-21T10:00:00.250Z");
    assert_eq!(r.session, "s1");
}

#[test]
fn bad_lines_are_errors() {
    for bad in [
        "",
        "not json",
        "{}",
        r#"{"v":2,"ts":"2026-12-21T10:00:00Z","session":"s","payload":{}}"#,
        r#"{"v":1,"ts":"yesterday","session":"s","payload":{}}"#,
        r#"{"v":1,"ts":"2026-12-21T10:00:00Z","payload":{}}"#,
        r#"{"v":1,"ts":"2026-12-21T10:00:00Z","session":"s"}"#,
    ] {
        assert!(parse_line(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn kiln_lines_round_trip() {
    let ts = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    for event in [
        KilnEvent::SessionStarted {
            binding: Binding::External {
                id: "UX-1".into(),
                url: "https://x/UX-1".into(),
            },
            workspace: "/w".into(),
            cwd: "/w/r".into(),
            agent: "claude".into(),
            branch: Some("main".into()),
            pid: Some(42),
            resumed_from: Some("c-1".into()),
        },
        KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: "/w".into(),
            cwd: "/w".into(),
            agent: "a b".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        },
        KilnEvent::SessionRebound {
            binding: Binding::Ticket("kiln-3".into()),
        },
        KilnEvent::TerminalAttached { terminal: 7 },
        KilnEvent::TerminalExited { code: Some(3) },
        KilnEvent::TerminalExited { code: None },
        KilnEvent::StartFailed {
            error: "no such file".into(),
        },
        KilnEvent::SnapshotTaken {
            kind: SnapKind::Start,
            repo: "/w/r".into(),
            common: "/w/r/.git".into(),
            head: Some("abc".into()),
            tree: "def".into(),
            commit: "123".into(),
        },
        KilnEvent::SnapshotTaken {
            kind: SnapKind::End,
            repo: "/w/r".into(),
            common: "/w/r/.git".into(),
            head: None,
            tree: "def".into(),
            commit: "456".into(),
        },
        KilnEvent::SnapshotFailed {
            kind: SnapKind::End,
            error: "timed out".into(),
        },
    ] {
        let line = kiln_line("s9", ts, &event);
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        let rec = parse_line(line.trim_end()).unwrap();
        assert_eq!(rec.entry, Entry::Kiln(event));
        assert_eq!(rec.ts, ts);
        assert_eq!(rec.session, "s9");
    }
}

fn write(dir: &Path, text: &str) -> std::path::PathBuf {
    let p = dir.join("s1.jsonl");
    fs::write(&p, text).unwrap();
    p
}

#[test]
fn malformed_lines_are_skipped_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    let good = hook_line(r#"{"hook_event_name":"Stop"}"#);
    let p = write(
        dir.path(),
        &format!("{good}\nnot json\n\n{good}\r\n{{\"v\":1}}\n{good}\n"),
    );
    let tail = read_log(&p).unwrap();
    assert_eq!(tail.records.len(), 3);
    assert_eq!(tail.skipped, 2);
    assert!(!tail.partial);
    assert_eq!(tail.next_offset, fs::metadata(&p).unwrap().len());
}

/// At `assert_eq!(read_log(&p).unwrap().skipped, 1);`: A whole read counts the partial line as
/// skipped.
///
/// At `fs::write(&p, …`: Once the line is finished the tail picks it up.
#[test]
fn partial_last_line_is_left_for_later() {
    let dir = tempfile::tempdir().unwrap();
    let good = hook_line(r#"{"hook_event_name":"Stop"}"#);
    let (head, rest) = good.split_at(30);
    let p = write(dir.path(), &format!("{good}\n{head}"));
    let tail = read_from(&p, 0).unwrap();
    assert_eq!(tail.records.len(), 1);
    assert!(tail.partial);
    assert_eq!(tail.skipped, 0);
    assert_eq!(tail.next_offset, good.len() as u64 + 1);
    assert_eq!(read_log(&p).unwrap().skipped, 1);
    fs::write(&p, format!("{good}\n{head}{rest}\n")).unwrap();
    let tail2 = read_from(&p, tail.next_offset).unwrap();
    assert_eq!(tail2.records.len(), 1);
    assert!(!tail2.partial);
}

#[test]
fn unterminated_but_complete_last_line_is_consumed() {
    let dir = tempfile::tempdir().unwrap();
    let good = hook_line(r#"{"hook_event_name":"Stop"}"#);
    let p = write(dir.path(), &good);
    let tail = read_from(&p, 0).unwrap();
    assert_eq!(tail.records.len(), 1);
    assert_eq!(tail.next_offset, good.len() as u64);
}

#[test]
fn incremental_tail_by_offset() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("s1.jsonl");
    assert!(read_from(&p, 0).unwrap().records.is_empty());
    let a = hook_line(r#"{"hook_event_name":"SessionStart"}"#) + "\n";
    let b = hook_line(r#"{"hook_event_name":"Stop"}"#) + "\n";
    append_line(&p, &a).unwrap();
    let t1 = read_from(&p, 0).unwrap();
    assert_eq!(t1.records.len(), 1);
    assert_eq!(t1.next_offset, a.len() as u64);
    assert!(read_from(&p, t1.next_offset).unwrap().records.is_empty());
    append_line(&p, &b).unwrap();
    let t2 = read_from(&p, t1.next_offset).unwrap();
    assert_eq!(t2.records.len(), 1);
    assert_eq!(t2.records[0].entry, parse_line(b.trim_end()).unwrap().entry);
    assert_eq!(t2.next_offset, (a.len() + b.len()) as u64);
}

#[test]
fn invalid_utf8_does_not_fail_the_read() {
    let dir = tempfile::tempdir().unwrap();
    let good = hook_line(r#"{"hook_event_name":"Stop"}"#);
    let p = dir.path().join("s1.jsonl");
    let mut bytes = vec![0xff, 0xfe, b'\n'];
    bytes.extend_from_slice(good.as_bytes());
    bytes.push(b'\n');
    fs::write(&p, bytes).unwrap();
    let tail = read_log(&p).unwrap();
    assert_eq!((tail.records.len(), tail.skipped), (1, 1));
}
