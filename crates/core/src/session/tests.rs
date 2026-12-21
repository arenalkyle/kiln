#![allow(clippy::unwrap_used)]

use super::*;
use crate::events::{HookEvent, parse_line};

fn prefixes() -> Vec<ExternalPrefix> {
    vec![
        ExternalPrefix {
            prefix: "UX".into(),
            url_template: "https://linear.test/issue/{id}".into(),
        },
        ExternalPrefix {
            prefix: "Ops".into(),
            url_template: "https://ops.test/{id}".into(),
        },
    ]
}

fn external(id: &str, template: &str) -> Binding {
    Binding::External {
        id: id.into(),
        url: template.replace("{id}", id),
    }
}

#[test]
fn detects_ids_with_word_boundaries() {
    let d = Detector::new(&prefixes());
    let ux = |id: &str| Some(external(id, "https://linear.test/issue/{id}"));
    assert_eq!(d.detect("fix UX-12"), ux("UX-12"));
    assert_eq!(d.detect("UX-692"), ux("UX-692"));
    assert_eq!(d.detect("see (ux-7), thanks"), ux("UX-7"));
    assert_eq!(d.detect("feature/ux-692-fix-login"), ux("UX-692"));
    assert_eq!(d.detect("closes UX-1."), ux("UX-1"));
    assert_eq!(
        d.detect("OPS-5"),
        Some(external("Ops-5", "https://ops.test/{id}"))
    );
    // Earliest match wins across prefixes.
    assert_eq!(
        d.detect("ops-2 then UX-1"),
        Some(external("Ops-2", "https://ops.test/{id}"))
    );
}

#[test]
fn no_false_positives() {
    let d = Detector::new(&prefixes());
    for text in [
        "", "UXX-1", "aUX-1", "_UX-1", "1UX-1", "UX-", "UX-abc", "UX-12abc", "UX-1_2", "UX 12",
        "UXUX-3", "linux-5", "taxUX-1",
    ] {
        assert_eq!(d.detect(text), None, "{text:?}");
    }
    assert_eq!(Detector::new(&[]).detect("UX-1"), None);
    let empty = vec![ExternalPrefix {
        prefix: String::new(),
        url_template: String::new(),
    }];
    assert_eq!(Detector::new(&empty).detect("-1 x-2"), None);
}

#[test]
fn ids_are_unique_sortable_and_file_safe() {
    let ids: Vec<_> = (0..200).map(|_| SessionId::generate()).collect();
    let set: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(set.len(), ids.len());
    for id in &ids {
        assert_eq!(id.as_str().len(), 20);
        assert!(SessionId::parse(id.as_str()).is_ok());
    }
    assert!(SessionId::parse("").is_err());
    assert!(SessionId::parse("../x").is_err());
    assert!(SessionId::parse("a b").is_err());
}

#[test]
fn bindings_round_trip_json() {
    for b in [
        Binding::Ticket("kiln-12.1".into()),
        external("UX-1", "https://x/{id}"),
        Binding::Scratch,
    ] {
        assert_eq!(Binding::from_json(&b.to_json()), Some(b));
    }
    assert_eq!(
        Binding::from_json(&serde_json::json!({"kind": "other"})),
        None
    );
    assert_eq!(Binding::Scratch.label(), "Scratch");
    assert_eq!(Binding::Ticket("kiln-1".into()).label(), "kiln-1");
}

// -- lifecycle ------------------------------------------------------------------------------

fn kiln_rec(event: KilnEvent, sec: i64) -> Record {
    let ts = OffsetDateTime::from_unix_timestamp(1_800_000_000 + sec).unwrap();
    parse_line(crate::events::kiln_line("s1", ts, &event).trim_end()).unwrap()
}

fn hook_rec(payload: &str, sec: i64) -> Record {
    let ts =
        crate::events::format_ts(OffsetDateTime::from_unix_timestamp(1_800_000_000 + sec).unwrap());
    parse_line(&format!(
        "{{\"v\":1,\"ts\":\"{ts}\",\"session\":\"s1\",\"payload\":{payload}}}"
    ))
    .unwrap()
}

fn started(binding: Binding, branch: Option<&str>) -> SessionRecord {
    SessionRecord::from_started(&kiln_rec(
        KilnEvent::SessionStarted {
            binding,
            workspace: "/w".into(),
            cwd: "/w".into(),
            agent: "claude".into(),
            branch: branch.map(str::to_owned),
            pid: None,
            worktree: None,
        },
        0,
    ))
    .unwrap()
}

fn prompt(text: &str, sec: i64) -> Record {
    hook_rec(
        &serde_json::json!({"hook_event_name": "UserPromptSubmit", "prompt": text, "session_id": "agent-1"}).to_string(),
        sec,
    )
}

#[test]
fn lifecycle_starting_running_ended() {
    let d = Detector::new(&prefixes());
    let mut s = started(Binding::Scratch, None);
    assert_eq!(s.state, SessionState::Starting);
    s.apply(
        &kiln_rec(KilnEvent::TerminalAttached { terminal: 4 }, 1),
        &d,
    );
    assert_eq!((s.state, s.terminal), (SessionState::Starting, Some(4)));
    s.apply(
        &hook_rec(
            r#"{"hook_event_name":"SessionStart","session_id":"agent-1"}"#,
            2,
        ),
        &d,
    );
    assert_eq!(s.state, SessionState::Running);
    assert_eq!(s.agent_session.as_deref(), Some("agent-1"));
    s.apply(&hook_rec(r#"{"hook_event_name":"Stop"}"#, 3), &d);
    assert_eq!(s.state, SessionState::Running);
    s.apply(
        &hook_rec(r#"{"hook_event_name":"SessionEnd","reason":"clear"}"#, 4),
        &d,
    );
    assert_eq!(s.state, SessionState::Ended);
    assert_eq!(s.end_reason.as_deref(), Some("clear"));
    s.apply(
        &kiln_rec(KilnEvent::TerminalExited { code: Some(0) }, 5),
        &d,
    );
    assert_eq!((s.state, s.exit_code), (SessionState::Ended, Some(0)));
    // The first end wins.
    assert_eq!(s.end_reason.as_deref(), Some("clear"));
    assert_eq!(s.ended_at.unwrap().unix_timestamp(), 1_800_000_004);
    assert_eq!(s.events, 3);
}

#[test]
fn terminal_exit_ends_a_session_without_hooks() {
    let d = Detector::default();
    let mut s = started(Binding::Scratch, None);
    s.apply(
        &kiln_rec(KilnEvent::TerminalExited { code: Some(1) }, 1),
        &d,
    );
    assert_eq!(s.state, SessionState::Ended);
    assert_eq!(s.exit_code, Some(1));
    assert_eq!(s.end_reason.as_deref(), Some("terminal exited"));
}

#[test]
fn failed_start_ends_the_session() {
    let mut s = started(Binding::Scratch, None);
    s.apply(
        &kiln_rec(
            KilnEvent::StartFailed {
                error: "boom".into(),
            },
            1,
        ),
        &Detector::default(),
    );
    assert_eq!(s.state, SessionState::Ended);
    assert_eq!(s.end_reason.as_deref(), Some("start failed: boom"));
}

#[test]
fn counts_tools_prompts_and_subagents() {
    let d = Detector::default();
    let mut s = started(Binding::Scratch, None);
    s.apply(&prompt("hello", 1), &d);
    s.apply(
        &hook_rec(
            r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{}}"#,
            2,
        ),
        &d,
    );
    s.apply(
        &hook_rec(
            r#"{"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{}}"#,
            3,
        ),
        &d,
    );
    s.apply(
        &hook_rec(
            r#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{},"agent_id":"x"}"#,
            4,
        ),
        &d,
    );
    s.apply(&hook_rec(r#"{"hook_event_name":"SubagentStop"}"#, 5), &d);
    assert_eq!(
        (s.events, s.prompts, s.tools, s.subagent_events),
        (5, 1, 1, 2)
    );
}

#[test]
fn subagent_session_end_does_not_end_the_session() {
    let d = Detector::default();
    let mut s = started(Binding::Scratch, None);
    s.apply(
        &hook_rec(r#"{"hook_event_name":"SessionEnd","agent_id":"x"}"#, 1),
        &d,
    );
    assert_eq!(s.state, SessionState::Running);
}

// -- binding --------------------------------------------------------------------------------

#[test]
fn scratch_binds_to_an_external_ticket_from_the_first_prompt() {
    let d = Detector::new(&prefixes());
    let mut s = started(Binding::Scratch, None);
    s.apply(&prompt("please fix UX-12", 1), &d);
    assert_eq!(
        s.binding,
        external("UX-12", "https://linear.test/issue/{id}")
    );
    // Later prompts never rebind.
    s.apply(&prompt("also UX-99", 2), &d);
    assert_eq!(s.binding.id(), Some("UX-12"));
}

#[test]
fn scratch_binds_from_the_branch_when_the_prompt_has_no_id() {
    let d = Detector::new(&prefixes());
    let mut s = started(Binding::Scratch, Some("feature/ux-692-login"));
    s.apply(&prompt("make it faster", 1), &d);
    assert_eq!(s.binding.id(), Some("UX-692"));
}

#[test]
fn prompt_beats_branch() {
    let d = Detector::new(&prefixes());
    let mut s = started(Binding::Scratch, Some("feature/ux-692-login"));
    s.apply(&prompt("work on UX-5", 1), &d);
    assert_eq!(s.binding.id(), Some("UX-5"));
}

#[test]
fn only_the_first_prompt_binds() {
    let d = Detector::new(&prefixes());
    let mut s = started(Binding::Scratch, None);
    s.apply(&prompt("hello", 1), &d);
    s.apply(&prompt("now UX-3", 2), &d);
    assert_eq!(s.binding, Binding::Scratch);
}

#[test]
fn ticket_binding_is_never_replaced() {
    let d = Detector::new(&prefixes());
    let mut s = started(Binding::Ticket("kiln-3".into()), Some("ux-1-x"));
    s.apply(&prompt("also fix UX-12", 1), &d);
    assert_eq!(s.binding, Binding::Ticket("kiln-3".into()));
}

#[test]
fn subagent_prompts_do_not_bind() {
    let d = Detector::new(&prefixes());
    let mut s = started(Binding::Scratch, None);
    s.apply(
        &hook_rec(
            r#"{"hook_event_name":"UserPromptSubmit","prompt":"UX-4","agent_id":"x"}"#,
            1,
        ),
        &d,
    );
    assert_eq!(s.binding, Binding::Scratch);
    assert_eq!(s.prompts, 0);
}

#[test]
fn hook_events_do_not_start_a_record() {
    let rec = hook_rec(r#"{"hook_event_name":"Stop"}"#, 1);
    assert!(SessionRecord::from_started(&rec).is_none());
    let _: Option<&HookEvent> = match &rec.entry {
        Entry::Hook(h) => Some(h),
        Entry::Kiln(_) => None,
    };
}
