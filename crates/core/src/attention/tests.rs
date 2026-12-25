use super::*;
use crate::clock::{self, Phase};
use crate::events::parse_line;
use crate::session::Binding;
use serde_json::json;

fn rec(sec: u32, payload: Value) -> Record {
    let line = json!({
        "v": 1,
        "ts": format!("2026-12-21T10:00:{sec:02}.000Z"),
        "session": "s1",
        "payload": payload,
    });
    parse_line(&line.to_string()).unwrap()
}

fn base(event: &str) -> Value {
    json!({
        "session_id": "abc", "transcript_path": "/home/u/.claude/projects/p/abc.jsonl",
        "cwd": "/w", "hook_event_name": event,
    })
}

fn with(event: &str, extra: Value) -> Value {
    let mut v = base(event);
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn pre(sec: u32, tool: &str, input: Value) -> Record {
    rec(
        sec,
        with(
            "PreToolUse",
            json!({"tool_name": tool, "tool_input": input}),
        ),
    )
}

fn post(sec: u32, tool: &str, input: Value, response: Value) -> Record {
    rec(
        sec,
        with(
            "PostToolUse",
            json!({"tool_name": tool, "tool_input": input, "tool_response": response}),
        ),
    )
}

fn permission(sec: u32) -> Record {
    rec(
        sec,
        with(
            "Notification",
            json!({"message": "Claude needs your permission to use Bash",
                   "notification_type": "permission_prompt"}),
        ),
    )
}

fn track(records: &[Record]) -> AttentionTracker {
    let mut t = AttentionTracker::default();
    for r in records {
        t.push(r);
    }
    t
}

#[test]
fn a_permission_prompt_after_a_tool_call_is_waiting_and_blocked() {
    let cmd = json!({"command": "rm -rf build"});
    let t = track(&[pre(1, "Bash", cmd), permission(2)]);
    let s = t.state();
    let w = s.waiting.as_ref().unwrap();
    assert_eq!(w.kind, WaitKind::Permission);
    assert_eq!(w.message, "Claude needs your permission to use Bash");
    assert_eq!(s.blocked_calls, 1);
    assert_eq!(s.last_tool.as_deref(), Some("Bash rm -rf build"));
    assert!(!s.idle);
    assert_eq!(
        s.transcript.as_deref(),
        Some("/home/u/.claude/projects/p/abc.jsonl")
    );
}

#[test]
fn later_main_agent_events_clear_the_wait() {
    let cmd = json!({"command": "ls"});
    let waiting = [pre(1, "Bash", cmd.clone()), permission(2)];
    for next in [
        post(3, "Bash", cmd.clone(), json!({"stdout": "ok"})),
        pre(3, "Read", json!({"file_path": "/w/a.txt"})),
        rec(3, with("UserPromptSubmit", json!({"prompt": "go on"}))),
        rec(3, base("Stop")),
    ] {
        let mut t = track(&waiting);
        assert!(t.state().waiting.is_some());
        t.push(&next);
        assert!(t.state().waiting.is_none(), "{next:?}");
        assert_eq!(t.state().blocked_calls, 1);
    }
}

/// At `let mut t = AttentionTracker::default();`: And a sub-agent's permission prompt makes no
/// item.
#[test]
fn sub_agent_events_neither_wait_nor_clear() {
    let cmd = json!({"command": "ls"});
    let mut t = track(&[pre(1, "Bash", cmd), permission(2)]);
    let sub = |event: &str, extra: Value| {
        let mut p = with(event, extra);
        p["agent_id"] = json!("agent-7");
        p
    };
    t.push(&rec(
        3,
        sub(
            "PostToolUse",
            json!({"tool_name": "Grep", "tool_input": {"pattern": "x"}}),
        ),
    ));
    t.push(&rec(4, sub("Stop", json!({}))));
    assert!(
        t.state().waiting.is_some(),
        "a sub-agent event cleared the wait"
    );
    let mut t = AttentionTracker::default();
    t.push(&rec(
        1,
        sub(
            "Notification",
            json!({"message": "needs permission", "notification_type": "permission_prompt"}),
        ),
    ));
    assert!(t.state().waiting.is_none());
    assert_eq!(t.state().blocked_calls, 0);
}

/// At `let old = rec`: Older Claude Code: no notification_type, the message tells.
#[test]
fn idle_and_unrelated_notifications() {
    let idle = rec(
        1,
        with(
            "Notification",
            json!({"message": "Claude is waiting for your input", "notification_type": "idle_prompt"}),
        ),
    );
    let t = track(&[rec(0, base("Stop")), idle]);
    assert_eq!(t.state().waiting.as_ref().unwrap().kind, WaitKind::Input);
    assert_eq!(t.state().blocked_calls, 0);

    let old = rec(
        1,
        with(
            "Notification",
            json!({"message": "Claude needs your permission to use Edit"}),
        ),
    );
    assert_eq!(
        track(&[old]).state().waiting.as_ref().map(|w| w.kind),
        Some(WaitKind::Permission)
    );
    let other = rec(
        2,
        with(
            "Notification",
            json!({"message": "Signed in", "notification_type": "auth_success"}),
        ),
    );
    let t = track(&[permission(1), other]);
    assert!(t.state().waiting.is_some());
    assert_eq!(wait_kind(Some("Build finished"), None), None);
}

#[test]
fn an_idle_prompt_leaves_an_open_wait_as_it_is() {
    let idle = rec(
        9,
        with(
            "Notification",
            json!({"message": "Claude is waiting for your input", "notification_type": "idle_prompt"}),
        ),
    );
    let question = rec(
        1,
        with(
            "Notification",
            json!({"message": "Which one?", "notification_type": "elicitation_dialog"}),
        ),
    );
    for open in [permission(1), question] {
        let before = track(std::slice::from_ref(&open)).state().waiting.clone();
        assert!(before.is_some());
        assert_eq!(track(&[open, idle.clone()]).state().waiting, before);
    }
}

/// At `let t = track(&[permission(1)]);`: A permission prompt with no tool call pending counts
/// nothing.
#[test]
fn blocked_calls_count_once_per_call() {
    let a = json!({"command": "a"});
    let b = json!({"command": "b"});
    let mut t = track(&[pre(1, "Bash", a.clone()), permission(2), permission(3)]);
    assert_eq!(t.state().blocked_calls, 1, "two prompts for one call");
    t.push(&post(4, "Bash", a, json!({"stdout": ""})));
    t.push(&pre(5, "Bash", b.clone()));
    t.push(&permission(6));
    assert_eq!(t.state().blocked_calls, 2);
    let t = track(&[permission(1)]);
    assert_eq!(t.state().blocked_calls, 0);
    assert!(t.state().waiting.is_some());
}

/// At `let t = track(&`: Already counted through its prompt: not twice.
#[test]
fn a_rejected_call_counts_when_it_was_not_counted() {
    let c = json!({"file_path": "/w/b.txt"});
    let denied =
        json!("The user doesn't want to proceed with this tool use. The tool use was rejected");
    let t = track(&[
        pre(1, "Edit", c.clone()),
        post(2, "Edit", c.clone(), denied.clone()),
    ]);
    assert_eq!(t.state().blocked_calls, 1);
    let t = track(&[
        pre(1, "Edit", c.clone()),
        permission(2),
        post(3, "Edit", c, denied),
    ]);
    assert_eq!(t.state().blocked_calls, 1);
}

#[test]
fn working_idle_and_last_tool_labels() {
    let mut t = AttentionTracker::default();
    assert!(t.state().idle);
    t.push(&rec(1, with("SessionStart", json!({"source": "startup"}))));
    assert!(t.state().idle);
    t.push(&pre(2, "Edit", json!({"file_path": "C:\\w\\src\\b.txt"})));
    assert!(!t.state().idle);
    assert_eq!(t.state().last_tool.as_deref(), Some("Edit b.txt"));
    t.push(&pre(3, "Grep", json!({"pattern": "needle"})));
    assert_eq!(t.state().last_tool.as_deref(), Some("Grep needle"));
    t.push(&pre(4, "TodoWrite", json!({"todos": []})));
    assert_eq!(t.state().last_tool.as_deref(), Some("TodoWrite"));
    t.push(&rec(5, base("Stop")));
    assert!(t.state().idle);
    assert_eq!(t.state().last_tool.as_deref(), Some("TodoWrite"));
    let long = json!({"command": "cargo test --workspace --all-targets -- --nocapture please"});
    let label = tool_label("Bash", &long);
    assert!(
        label.chars().count() <= "Bash ".len() + TARGET_CHARS,
        "{label}"
    );
    assert!(label.ends_with('\u{2026}'));
}

#[test]
fn refresh_reads_incrementally_and_restarts_on_a_shorter_log() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("s1.jsonl");
    let line = |r: &Value| format!("{r}\n");
    let wrap = |sec: u32, p: Value| {
        line(
            &json!({"v":1,"ts":format!("2026-12-21T10:00:{sec:02}.000Z"),"session":"s1","payload":p}),
        )
    };
    let first = wrap(
        1,
        with(
            "PreToolUse",
            json!({"tool_name":"Bash","tool_input":{"command":"ls"}}),
        ),
    );
    std::fs::write(&log, &first).unwrap();
    let mut t = AttentionTracker::default();
    assert_eq!(t.refresh(&log).unwrap(), 1);
    assert_eq!(t.refresh(&log).unwrap(), 0);
    let second = wrap(
        2,
        with(
            "Notification",
            json!({"message":"x","notification_type":"permission_prompt"}),
        ),
    );
    std::fs::write(&log, format!("{first}{second}")).unwrap();
    assert_eq!(t.refresh(&log).unwrap(), 1);
    assert!(t.state().waiting.is_some());
    std::fs::write(&log, wrap(3, base("Stop"))).unwrap();
    assert_eq!(t.refresh(&log).unwrap(), 1);
    assert!(t.state().waiting.is_none());
    assert_eq!(t.state().blocked_calls, 0, "restarted from the new log");
}

#[test]
fn open_tools_count_calls_without_a_result_and_parallel_calls_are_independent() {
    let (a, b) = (json!({"command": "a"}), json!({"command": "b"}));
    let mut t = track(&[pre(1, "Bash", a.clone()), pre(2, "Bash", b.clone())]);
    assert_eq!(t.state().open_tools, 2);
    t.push(&post(3, "Bash", b, json!({})));
    assert_eq!(t.state().open_tools, 1);
    t.push(&post(4, "Bash", a, json!({})));
    assert_eq!(t.state().open_tools, 0);
    t.push(&post(5, "Bash", json!({"command": "z"}), json!({})));
    assert_eq!(t.state().open_tools, 0);
}

/// At `let t = track(&[pre(1, "Bash", json!({"command": …`: A permission notification does not
/// close the call.
#[test]
fn a_call_that_never_reports_back_is_forgotten_by_the_turn_ending_or_a_new_prompt() {
    let cmd = json!({"command": "rm x"});
    let open = [pre(1, "Bash", cmd)];
    for next in [
        rec(3, base("Stop")),
        rec(3, with("UserPromptSubmit", json!({"prompt": "no"}))),
        rec(3, with("SessionEnd", json!({"reason": "other"}))),
        rec(
            3,
            with(
                "Notification",
                json!({"message": "Claude is waiting for your input", "notification_type": "idle_prompt"}),
            ),
        ),
    ] {
        let mut t = track(&open);
        assert_eq!(t.state().open_tools, 1);
        t.push(&next);
        assert_eq!(t.state().open_tools, 0, "{next:?}");
    }
    let t = track(&[pre(1, "Bash", json!({"command": "x"})), permission(2)]);
    assert_eq!(t.state().open_tools, 1);
}

#[test]
fn sub_agent_tool_calls_are_not_open_calls_and_the_last_prompt_is_kept() {
    let mut p = with("PreToolUse", json!({"tool_name": "Bash", "tool_input": {}}));
    p["agent_id"] = json!("sub1");
    let mut t = track(&[rec(1, p)]);
    assert_eq!(t.state().open_tools, 0);
    assert!(t.state().last_prompt.is_none());
    t.push(&rec(2, with("UserPromptSubmit", json!({"prompt": "go"}))));
    let at = t.state().last_prompt.unwrap();
    t.push(&rec(3, base("Stop")));
    assert_eq!(t.state().last_prompt, Some(at));
}

#[test]
fn a_failed_call_closes_its_tool_and_a_permission_request_changes_nothing() {
    let mut tracker = AttentionTracker::default();
    let input = json!({"command": "cargo test"});
    tracker.push(&pre(1, "Bash", input.clone()));
    let open = tracker.state.clone();
    tracker.push(&rec(
        2,
        with(
            "PermissionRequest",
            json!({"tool_name": "Bash", "tool_input": input}),
        ),
    ));
    assert_eq!(tracker.state, open);
    tracker.push(&rec(
        3,
        with(
            "PostToolUseFailure",
            json!({"tool_name": "Bash", "tool_input": input, "error": "Exit code 1"}),
        ),
    ));
    assert!(tracker.pending.is_empty());
}

#[test]
fn a_resumed_conversation_is_held_until_its_first_prompt() {
    let line = r#"{"v":1,"ts":"2026-01-01T00:00:00Z","session":"s","kiln":{"type":"session_started","binding":{"kind":"scratch"},"workspace":"w","cwd":"c","agent":"claude","resumed_from":"abc"}}"#;
    let mut t = AttentionTracker::default();
    t.push(&parse_line(line).expect("line"));
    assert!(t.state().resumed_unprompted);
    t.push(&rec(1, with("SessionStart", json!({"source": "resume"}))));
    assert!(t.state().resumed_unprompted);
    t.push(&rec(2, with("UserPromptSubmit", json!({"prompt": "go"}))));
    assert!(!t.state().resumed_unprompted);
}

#[test]
fn the_clock_follows_prompt_permission_and_turn_end() {
    use time::macros::datetime;
    let mut t = AttentionTracker::default();
    let phase = |t: &AttentionTracker| clock::of(t.state()).map(|c| (c.phase, c.since));
    t.push(&rec(0, with("UserPromptSubmit", json!({"prompt": "go"}))));
    let start = datetime!(2026-12-21 10:00:00 UTC);
    assert_eq!(phase(&t), Some((Phase::Working, start)));
    t.push(&pre(5, "Bash", json!({"command": "ls"})));
    t.push(&permission(6));
    let asked = datetime!(2026-12-21 10:00:06 UTC);
    assert_eq!(phase(&t), Some((Phase::Waiting, asked)));
    t.push(&post(20, "Bash", json!({"command": "ls"}), json!({})));
    let resumed = datetime!(2026-12-21 10:00:20 UTC);
    assert_eq!(phase(&t), Some((Phase::Working, resumed)));
    t.push(&rec(30, with("Stop", json!({}))));
    let ended = datetime!(2026-12-21 10:00:30 UTC);
    assert_eq!(phase(&t), Some((Phase::Done, ended)));
    t.push(&rec(
        40,
        with("UserPromptSubmit", json!({"prompt": "again"})),
    ));
    let again = datetime!(2026-12-21 10:00:40 UTC);
    assert_eq!(phase(&t), Some((Phase::Working, again)));
}

#[test]
fn a_session_without_a_prompt_has_no_clock() {
    let mut t = AttentionTracker::default();
    t.push(&rec(0, with("Stop", json!({}))));
    assert_eq!(clock::of(t.state()), None);
}

fn at(sec: i64) -> OffsetDateTime {
    time::macros::datetime!(2026-12-21 10:00:00 UTC) + Duration::seconds(sec)
}

fn phase(t: &AttentionTracker) -> Option<(Phase, OffsetDateTime)> {
    clock::of(t.state()).map(|c| (c.phase, c.since))
}

fn prompt(sec: u32) -> Record {
    rec(sec, with("UserPromptSubmit", json!({"prompt": "go"})))
}

fn idle_prompt(sec: u32) -> Record {
    rec(
        sec,
        with(
            "Notification",
            json!({"message": "Claude is waiting for your input",
                   "notification_type": "idle_prompt"}),
        ),
    )
}

#[test]
fn the_idle_reminder_after_stop_stays_done() {
    let t = track(&[prompt(0), rec(5, with("Stop", json!({}))), idle_prompt(55)]);
    assert_eq!(phase(&t), Some((Phase::Done, at(5))));
}

/// At `let t = track(&[prompt(0), idle_prompt(50)]);`: Without a tool call no hook is sent; the
/// reminder is the first sign.
#[test]
fn an_interrupt_ends_the_turn() {
    let failed = rec(
        7,
        with(
            "PostToolUseFailure",
            json!({"tool_name": "Bash", "tool_input": {"command": "ls"},
                   "error": "interrupted", "is_interrupt": true}),
        ),
    );
    let t = track(&[prompt(0), pre(5, "Bash", json!({"command": "ls"})), failed]);
    assert_eq!(phase(&t), Some((Phase::Done, at(7))));
    assert_eq!(t.state().open_tools, 0);
    let t = track(&[prompt(0), idle_prompt(50)]);
    assert_eq!(phase(&t), Some((Phase::Done, at(50))));
}

#[test]
fn done_keeps_its_first_stamp_and_a_compaction_is_not_an_end() {
    let start = |sec, source| rec(sec, with("SessionStart", json!({"source": source})));
    let mut t = track(&[prompt(0), start(10, "compact")]);
    assert_eq!(phase(&t), Some((Phase::Working, at(0))));
    t.push(&rec(20, with("Stop", json!({}))));
    t.push(&rec(30, with("SessionEnd", json!({"reason": "exit"}))));
    t.push(&start(40, "resume"));
    assert_eq!(phase(&t), Some((Phase::Done, at(20))));
}

#[test]
fn sub_agents_running_after_stop_leave_it_done() {
    let sub = |sec, event: &str| {
        rec(
            sec,
            with(
                event,
                json!({"agent_id": "a1", "tool_name": "Bash", "tool_input": {"command": "ls"}}),
            ),
        )
    };
    let t = track(&[
        prompt(0),
        rec(5, with("Stop", json!({}))),
        sub(8, "PreToolUse"),
        sub(9, "PostToolUse"),
        sub(12, "SubagentStop"),
    ]);
    assert_eq!(phase(&t), Some((Phase::Done, at(5))));
}

#[test]
fn a_permission_in_mid_turn_is_waiting_through_the_reminder() {
    let cmd = json!({"command": "ls"});
    let mut t = track(&[prompt(0), pre(5, "Bash", cmd.clone()), permission(6)]);
    assert_eq!(phase(&t), Some((Phase::Waiting, at(6))));
    t.push(&idle_prompt(58));
    assert_eq!(phase(&t), Some((Phase::Waiting, at(6))));
    t.push(&post(59, "Bash", cmd, json!({})));
    assert_eq!(phase(&t), Some((Phase::Working, at(59))));
}

#[test]
fn a_killed_session_is_done_once_its_record_ends() {
    let t = track(&[prompt(0), pre(5, "Bash", json!({"command": "ls"}))]);
    let mut record = SessionRecord {
        id: "s1".into(),
        state: SessionState::Running,
        binding: Binding::Scratch,
        workspace: "w".into(),
        cwd: "c".into(),
        agent: "claude".into(),
        branch: None,
        terminal: None,
        pid: None,
        started_at: at(0),
        last_event_at: Some(at(5)),
        ended_at: None,
        end_reason: None,
        exit_code: None,
        agent_session: None,
        events: 2,
        subagent_events: 0,
        prompts: 1,
        tools: 1,
        skipped_lines: 0,
        account: None,
    };
    let clock = |r: &SessionRecord| clock::of_record(r, t.state()).map(|c| (c.phase, c.since));
    assert_eq!(clock(&record), Some((Phase::Working, at(0))));
    record.state = SessionState::Ended;
    assert_eq!(clock(&record), Some((Phase::Done, at(5))));
    record.ended_at = Some(at(30));
    assert_eq!(clock(&record), Some((Phase::Done, at(30))));
}
