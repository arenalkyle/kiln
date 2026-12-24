#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Write;

use serde_json::{Value, json};

use super::*;
use crate::checks::CheckKind;
use crate::digest::DigestTracker;
use crate::events::append_line;
use crate::session::Binding;

struct Log {
    tmp: tempfile::TempDir,
    tracker: DigestTracker,
    at: u32,
}

impl Log {
    fn new() -> Self {
        Self {
            tmp: tempfile::tempdir().unwrap(),
            tracker: DigestTracker::new("/work/repo", Vec::new()),
            at: 0,
        }
    }

    fn transcript(&self) -> String {
        let path = self.tmp.path().join("t.jsonl");
        path.to_string_lossy().into_owned()
    }

    fn says(&self, content: Value, sidechain: bool) -> &Self {
        let line = json!({"type": "assistant", "isSidechain": sidechain,
            "timestamp": format!("2026-12-23T10:{:02}:{:02}.500Z", self.at / 60, self.at % 60),
            "message": {"role": "assistant", "content": content}});
        self.raw(&format!("{line}\n"));
        self
    }

    fn text(&self, text: &str) -> &Self {
        self.says(json!([{"type": "text", "text": text}]), false)
    }

    fn raw(&self, text: &str) {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.transcript())
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    fn send(&mut self, mut payload: Value) -> &mut Self {
        self.at += 1;
        if payload.get("transcript_path").is_none() {
            payload["transcript_path"] = json!(self.transcript());
        }
        let line = json!({"v": 1,
            "ts": format!("2026-12-23T10:{:02}:{:02}Z", self.at / 60, self.at % 60),
            "session": "s", "payload": payload});
        append_line(&self.log(), &format!("{line}\n")).unwrap();
        self
    }

    fn log(&self) -> std::path::PathBuf {
        self.tmp.path().join("s.jsonl")
    }

    fn prompt(&mut self, text: &str) -> &mut Self {
        self.send(json!({"hook_event_name": "UserPromptSubmit", "prompt": text}))
    }

    fn call(&mut self, name: &str, tool: &str, id: &str, input: Value) -> &mut Self {
        self.send(json!({"hook_event_name": name, "tool_name": tool,
            "tool_use_id": id, "tool_input": input}))
    }

    fn done(&mut self, tool: &str, id: &str, input: Value, response: Value) -> &mut Self {
        self.send(json!({"hook_event_name": "PostToolUse", "tool_name": tool,
            "tool_use_id": id, "tool_input": input, "tool_response": response}))
    }

    fn stop(&mut self, message: &str) -> &mut Self {
        self.send(json!({"hook_event_name": "Stop", "last_assistant_message": message}))
    }

    fn live(&mut self) -> Live {
        let log = self.log();
        self.tracker.refresh(&log).unwrap();
        self.tracker.digest().live
    }
}

#[test]
fn the_prompt_is_the_users_own() {
    let mut log = Log::new();
    log.prompt("Fix the <div> in the header");
    log.prompt("<task-notification>\n<task-id>a</task-id>\n</task-notification>");
    assert_eq!(
        log.live().asked.as_deref(),
        Some("Fix the <div> in the header")
    );
    log.prompt("<b>bold</b> and more <b>too</b>");
    assert!(log.live().asked.unwrap().starts_with("<b>bold</b> and"));
}

#[test]
fn why_is_the_last_three_texts_since_the_prompt() {
    let mut log = Log::new();
    log.text("old answer");
    log.prompt("go");
    log.text("one").text("two");
    log.says(json!([{"type": "thinking", "thinking": "secret"}]), false);
    log.says(
        json!([{"type": "tool_use", "name": "Bash", "input": {}}]),
        false,
    );
    log.says(json!([{"type": "text", "text": "from a sub-agent"}]), true);
    log.raw("not json \"assistant\" \"text\"\n");
    log.text("three").text("four");
    assert_eq!(log.live().why, ["two", "three", "four"]);
    log.raw("{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\"");
    assert_eq!(log.live().why, ["two", "three", "four"]);
    log.raw(",\"text\":\"five\"}]}}\n");
    assert_eq!(log.live().why, ["three", "four", "five"]);
}

#[test]
fn a_missing_transcript_leaves_why_out() {
    let mut log = Log::new();
    log.prompt("go");
    let live = log.live();
    assert!(live.why.is_empty());
    assert_eq!(live.asked.as_deref(), Some("go"));
}

#[test]
fn only_the_end_of_a_long_transcript_is_read_first() {
    let mut log = Log::new();
    log.prompt("go");
    log.text("early");
    let filler = format!("{}\n", "x".repeat(1000));
    log.raw(&filler.repeat(1100));
    log.text("late");
    assert_eq!(log.live().why, ["late"]);
}

#[test]
fn doing_names_the_open_call_and_counts_sub_agents() {
    let mut log = Log::new();
    log.prompt("go");
    log.call(
        "PreToolUse",
        "Task",
        "1",
        json!({"description": "Look around"}),
    );
    log.send(
        json!({"hook_event_name": "PreToolUse", "tool_name": "Read", "agent_id": "x",
        "tool_use_id": "2", "tool_input": {"file_path": "/a/b.rs"}}),
    );
    assert_eq!(
        log.live().doing,
        Some(Doing {
            text: Some("Look around".into()),
            subagent_calls: 1
        })
    );
    log.send(json!({"hook_event_name": "SubagentStop", "agent_id": "x"}));
    log.done("Task", "1", json!({}), json!({}));
    assert_eq!(log.live().doing, None);
    log.call("PreToolUse", "Bash", "3", json!({"command": "ls -la"}));
    assert_eq!(
        log.live().doing.unwrap().text.as_deref(),
        Some("Bash ls -la")
    );
}

#[test]
fn the_final_message_replaces_why_and_doing_until_the_next_prompt() {
    let mut log = Log::new();
    log.prompt("go");
    log.text("working");
    log.stop("All done.");
    let live = log.live();
    assert_eq!(live.finished.as_deref(), Some("All done."));
    assert!(live.why.is_empty() && live.doing.is_none() && live.idle);
    log.prompt("again");
    log.text("on it");
    let live = log.live();
    assert_eq!(live.finished, None);
    assert_eq!(live.why, ["on it"]);
    assert!(!live.idle);
}

#[test]
fn a_permission_stays_until_that_agent_does_something() {
    let command = format!("echo {}", "long ".repeat(300));
    let ask = |log: &mut Log, id: &str| {
        let input = json!({"command": command});
        log.call("PreToolUse", "Bash", id, input.clone());
        log.call("PermissionRequest", "Bash", id, input);
        log.send(json!({"hook_event_name": "Notification",
            "notification_type": "permission_prompt", "message": "needs permission"}));
    };
    let mut log = Log::new();
    log.prompt("go");
    ask(&mut log, "1");
    log.send(
        json!({"hook_event_name": "PreToolUse", "tool_name": "Read", "agent_id": "x",
        "tool_use_id": "9", "tool_input": {"file_path": "/a"}}),
    );
    let permission = log.live().permission.unwrap();
    assert_eq!(permission.text, command);
    assert!(!permission.subagent);

    log.done("Bash", "1", json!({"command": command}), json!({}));
    assert_eq!(log.live().permission, None, "answered");

    ask(&mut log, "2");
    assert!(log.live().permission.is_some());
    log.stop("I was not allowed.");
    assert_eq!(log.live().permission, None, "denied");
}

#[test]
fn a_plan_comes_from_todos_or_tasks() {
    let item = |text: &str, state| PlanItem {
        text: text.into(),
        state,
    };
    let mut log = Log::new();
    log.done(
        "TodoWrite",
        "1",
        json!({"todos": [
            {"content": "alpha", "status": "completed", "activeForm": "Doing alpha"},
            {"content": "beta", "status": "in_progress", "activeForm": "Doing beta"}]}),
        json!({}),
    );
    assert_eq!(
        log.live().plan,
        [
            item("alpha", PlanState::Done),
            item("beta", PlanState::InProgress)
        ]
    );

    let mut log = Log::new();
    for (id, subject) in [("1", "alpha"), ("2", "beta"), ("3", "gamma")] {
        let input = json!({"subject": subject, "description": subject});
        let response = json!({"task": {"id": id, "subject": subject}});
        log.done("TaskCreate", id, input, response);
    }
    for (id, status) in [("1", "completed"), ("2", "in_progress"), ("3", "deleted")] {
        let response = json!({"success": true, "taskId": id});
        log.done(
            "TaskUpdate",
            status,
            json!({"taskId": id, "status": status}),
            response,
        );
    }
    assert_eq!(
        log.live().plan,
        [
            item("alpha", PlanState::Done),
            item("beta", PlanState::InProgress)
        ]
    );
}

fn record(state: SessionState) -> SessionRecord {
    SessionRecord {
        id: "s".into(),
        state,
        binding: Binding::Ticket("kiln-1".into()),
        workspace: String::new(),
        cwd: "/work/repo".into(),
        agent: "claude".into(),
        branch: None,
        terminal: None,
        pid: None,
        started_at: OffsetDateTime::UNIX_EPOCH,
        last_event_at: None,
        ended_at: (state == SessionState::Ended).then_some(OffsetDateTime::UNIX_EPOCH),
        end_reason: None,
        exit_code: None,
        agent_session: None,
        events: 0,
        subagent_events: 0,
        prompts: 0,
        tools: 0,
        skipped_lines: 0,
        account: None,
    }
}

#[test]
fn the_card_has_the_state_and_the_latest_check_of_each_kind() {
    let mut log = Log::new();
    log.prompt("go");
    for (id, command) in [
        ("1", "cargo build"),
        ("2", "cargo test"),
        ("3", "cargo build"),
    ] {
        let input = json!({"command": command});
        log.call("PreToolUse", "Bash", id, input.clone());
        log.done("Bash", id, input, json!({"stdout": ""}));
    }
    log.call("PreToolUse", "Bash", "4", json!({"command": "rm x"}));
    log.call("PermissionRequest", "Bash", "4", json!({"command": "rm x"}));
    log.live();
    let digest = log.tracker.digest();

    let card = LiveCard::new(&record(SessionState::Running), &digest, Vec::new());
    assert_eq!(card.state, CardState::Waiting);
    assert_eq!(card.ticket.as_deref(), Some("kiln-1"));
    let kinds: Vec<CheckKind> = card.checks.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [CheckKind::Build, CheckKind::Test]);

    let card = LiveCard::new(&record(SessionState::Ended), &digest, Vec::new());
    assert_eq!(card.state, CardState::Ended);
    assert!(card.live.permission.is_none() && card.live.doing.is_none());
    assert_eq!(card.live.asked.as_deref(), Some("go"));
}

#[test]
fn texts_are_cut_at_a_word_by_characters() {
    assert_eq!(cut_words("abc def", 7), "abc def");
    assert_eq!(cut_words("abc defg", 7), "abc…");
    assert_eq!(cut_words("abc de fgh", 7), "abc de…");
    assert_eq!(cut_words("abcdefghij", 5), "abcd…");
    let long = "äöü€ ".repeat(200);
    let cut = cut_words(&long, ASKED_CHARS);
    assert!(
        cut.chars().count() <= ASKED_CHARS && cut.ends_with("€…"),
        "{cut}"
    );
    let mut log = Log::new();
    log.prompt(&long);
    log.text(&"日本語".repeat(400));
    let live = log.live();
    assert!(live.asked.unwrap().chars().count() <= ASKED_CHARS);
    assert_eq!(live.why[0].chars().count(), WHY_CHARS);
}

#[test]
fn changed_files_are_due_every_five_seconds_until_the_end() {
    let mut cache = ChangedCache::default();
    let now = Instant::now();
    assert!(cache.is_due("s", false, now));
    cache.sessions.insert(
        "s".into(),
        Seen {
            at: now,
            ended: false,
            files: Vec::new(),
        },
    );
    assert!(!cache.is_due("s", false, now + Duration::from_secs(4)));
    assert!(cache.is_due("s", false, now + CHANGED_EVERY));
    assert!(cache.is_due("s", true, now));
    cache.sessions.get_mut("s").unwrap().ended = true;
    assert!(!cache.is_due("s", true, now + Duration::from_secs(60)));
}

#[test]
fn without_a_prompt_of_the_users_there_is_no_why() {
    let mut log = Log::new();
    log.text("from the old conversation");
    log.send(json!({"hook_event_name": "SessionStart", "source": "resume"}));
    assert!(log.live().why.is_empty());
    log.prompt("<task-notification>done</task-notification>");
    log.text("noted");
    assert!(log.live().why.is_empty());
}

#[test]
fn an_interrupted_call_ends_the_turn() {
    let mut log = Log::new();
    log.prompt("go");
    log.send(
        json!({"hook_event_name": "PreToolUse", "tool_name": "Read", "agent_id": "x",
        "tool_use_id": "9", "tool_input": {"file_path": "/a"}}),
    );
    log.call("PreToolUse", "Bash", "1", json!({"command": "sleep 9"}));
    log.call(
        "PermissionRequest",
        "Bash",
        "1",
        json!({"command": "sleep 9"}),
    );
    log.send(
        json!({"hook_event_name": "PostToolUseFailure", "tool_name": "Bash",
        "tool_use_id": "1", "tool_input": {"command": "sleep 9"}, "error": "interrupted",
        "is_interrupt": true}),
    );
    let live = log.live();
    assert!(live.idle);
    assert_eq!((live.doing, live.permission), (None, None));
}

#[test]
fn sub_agent_calls_do_not_outlive_a_prompt_or_a_stop() {
    let sub = json!({"hook_event_name": "PreToolUse", "tool_name": "Read", "agent_id": "x",
        "tool_use_id": "9", "tool_input": {"file_path": "/a"}});
    let mut log = Log::new();
    log.send(sub.clone());
    log.prompt("go");
    assert_eq!(log.live().doing, None);
    log.send(sub);
    log.stop("");
    assert_eq!(log.live().doing, None);
}

#[test]
fn clear_and_resume_drop_the_conversation() {
    for source in ["clear", "resume"] {
        let mut log = Log::new();
        log.prompt("go");
        log.text("working");
        log.done(
            "TodoWrite",
            "1",
            json!({"todos": [{"content": "a", "status": "pending"}]}),
            json!({}),
        );
        log.stop("done");
        log.send(json!({"hook_event_name": "SessionStart", "source": source}));
        let live = log.live();
        assert_eq!((live.asked, live.finished), (None, None), "{source}");
        assert!(live.why.is_empty() && live.plan.is_empty(), "{source}");
    }
}

#[test]
fn a_truncated_log_or_transcript_is_read_again() {
    let mut log = Log::new();
    log.prompt("first");
    log.text("a long text that is soon gone");
    assert_eq!(log.live().why.len(), 1);
    fs::write(log.transcript(), "").unwrap();
    log.text("new");
    assert_eq!(log.live().why, ["new"]);
    fs::write(log.log(), "").unwrap();
    assert_eq!(log.live().asked, None);
    log.prompt("second");
    assert_eq!(log.live().asked.as_deref(), Some("second"));
}
