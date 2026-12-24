use std::fs;

use serde_json::json;
use time::Duration;

use super::*;
use crate::cards::{CardKind, CardOption};
use crate::events::{KilnEvent, append_line, format_ts, kiln_line};
use crate::session::{Binding, SessionId, workspace_key_of};
use crate::workspace::Workspace;

const A: &str = "0000aaaaaaaa00000001";
const B: &str = "0000bbbbbbbb00000002";

struct Env {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    Env { tmp, ws, dirs }
}

fn at(sec: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap() + Duration::seconds(sec)
}

impl Env {
    fn log(&self, id: &str) -> std::path::PathBuf {
        self.dirs.events_dir().join(format!("{id}.jsonl"))
    }

    fn cwd(&self) -> String {
        self.tmp.path().to_string_lossy().replace('\\', "/")
    }

    fn kiln(&self, id: &str, sec: i64, event: &KilnEvent) {
        append_line(&self.log(id), &kiln_line(id, at(sec), event)).unwrap();
    }

    fn start(&self, id: &str, sec: i64, ticket: &str) {
        let event = KilnEvent::SessionStarted {
            binding: Binding::Ticket(ticket.into()),
            workspace: workspace_key_of(&self.ws),
            cwd: self.cwd(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        };
        self.kiln(id, sec, &event);
    }

    fn hook(&self, id: &str, sec: i64, mut payload: Value) {
        payload["cwd"] = json!(self.cwd());
        let line = json!({"v": 1, "ts": format_ts(at(sec)), "session": id, "payload": payload});
        append_line(&self.log(id), &format!("{line}\n")).unwrap();
    }

    fn prompt(&self, id: &str, sec: i64, text: &str) {
        let payload = json!({"hook_event_name": "UserPromptSubmit", "prompt": text});
        self.hook(id, sec, payload);
    }

    fn edit(&self, id: &str, sec: i64, file: &str) {
        let path = format!("{}/{file}", self.cwd());
        let payload = json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
            "tool_input": {"file_path": path}, "tool_response": {}});
        self.hook(id, sec, payload);
    }

    fn bash(&self, id: &str, sec: i64, command: &str, stdout: &str) {
        let input = json!({"command": command});
        let pre = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
            "tool_input": input});
        self.hook(id, sec, pre);
        let post = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
            "tool_input": input, "tool_response": {"stdout": stdout, "stderr": ""}});
        self.hook(id, sec, post);
    }

    fn index(&self) -> Index {
        let mut index = Index::open(&self.ws, &self.dirs).unwrap();
        index.sync_sessions(&self.dirs, &[]).unwrap();
        index
    }

    fn timeline(&self, ticket: &str) -> Vec<TimelineEntry> {
        let index = self.index();
        let sessions = sessions_of(&index, ticket).unwrap();
        timeline(&index, &self.dirs, &[], &sessions)
            .unwrap()
            .entries
    }
}

/// `session letter: what`, one line per entry.
fn lines(entries: &[TimelineEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| {
            let who = if e.session == A { "a" } else { "b" };
            let what = match &e.kind {
                TimelineKind::Started => "started".to_owned(),
                TimelineKind::Ended { .. } => "ended".to_owned(),
                TimelineKind::Prompt { text } => format!("prompt {text}"),
                TimelineKind::Edits { files } => format!("edits {}", files.join(",")),
                TimelineKind::Check(run) => {
                    format!("check {} {}", run.command, run.outcome.as_str())
                }
                TimelineKind::Commit { hash, subject } => format!(
                    "commit {} {}",
                    hash.as_deref().unwrap_or("-"),
                    subject.as_deref().unwrap_or("-")
                ),
                TimelineKind::Asked { title, .. } => format!("asked {title}"),
                TimelineKind::Answered { answer, .. } => format!("answered {answer}"),
            };
            format!("{who}: {what}")
        })
        .collect()
}

#[test]
fn two_sessions_at_once_are_mixed_by_time_and_edits_group_per_session() {
    let e = env();
    e.start(A, 0, "kiln-1");
    e.start(B, 1, "KILN-1");
    e.prompt(A, 2, "fix it");
    e.edit(A, 3, "src/a.rs");
    e.edit(B, 4, "src/b.rs");
    e.edit(A, 5, "src/c.rs");
    e.edit(A, 6, "src/a.rs");
    e.bash(A, 7, "cargo test", "test result: ok. 3 passed; 0 failed");
    e.edit(A, 8, "src/a.rs");
    e.bash(A, 9, "ls", "");
    e.kiln(A, 10, &KilnEvent::TerminalExited { code: Some(0) });

    let got = lines(&e.timeline("kiln-1"));
    assert_eq!(
        got,
        [
            "a: started",
            "b: started",
            "a: prompt fix it",
            "a: edits src/a.rs,src/c.rs",
            "b: edits src/b.rs",
            "a: check cargo test pass",
            "a: edits src/a.rs",
            "a: ended",
        ]
    );
}

/// At `("git log --grep commit", "[main 6666666] not …`: Nothing to report: not a commit, unproven,
/// or a look only.
#[test]
fn commit_forms() {
    let e = env();
    e.start(A, 0, "kiln-1");
    let cases = [
        ("git commit -m one", "[main 1111111] one\n 1 file changed"),
        (
            "git commit -F - <<'EOF'\nfrom a heredoc\nEOF",
            "[main (root-commit) 2222222] from a heredoc",
        ),
        (
            "git -C sub commit --amend --no-edit",
            "[detached HEAD 3333333] amended",
        ),
        ("git commit -qm quiet", ""),
        ("rtk git commit -m short", "ok 4444444"),
        (
            "git add . && git commit -m two && git log -1",
            "[main 5555555] two\ncommit 5555555",
        ),
        ("git log --grep commit", "[main 6666666] not one"),
        ("git commit -m x || true", "nothing to commit"),
        ("git commit --dry-run", ""),
    ];
    for (n, (command, stdout)) in cases.iter().enumerate() {
        e.bash(A, 1 + n as i64, command, stdout);
    }
    let failed = json!({"hook_event_name": "PostToolUseFailure", "tool_name": "Bash",
        "tool_input": {"command": "git commit -m no"}, "error": "Exit code 1\nnothing to commit"});
    e.hook(A, 20, failed);
    let pushed = json!({"hook_event_name": "PostToolUseFailure", "tool_name": "Bash",
        "tool_input": {"command": "git commit -m yes && git push"},
        "error": "Exit code 1\n[main 7777777] yes\nrejected"});
    e.hook(A, 21, pushed);

    assert_eq!(
        lines(&e.timeline("kiln-1"))[1..],
        [
            "a: commit 1111111 one",
            "a: commit 2222222 from a heredoc",
            "a: commit 3333333 amended",
            "a: commit - -",
            "a: commit 4444444 -",
            "a: commit 5555555 two",
            "a: commit 7777777 yes",
        ]
    );
}

#[test]
fn a_rebound_session_brings_its_history() {
    let e = env();
    e.start(A, 0, "kiln-2");
    e.prompt(A, 1, "before");
    let binding = Binding::Ticket("kiln-1".into());
    e.kiln(A, 2, &KilnEvent::SessionRebound { binding });

    assert_eq!(
        lines(&e.timeline("kiln-1")),
        ["a: started", "a: prompt before"]
    );
    assert!(e.timeline("kiln-2").is_empty());
}

#[test]
fn a_missing_log_leaves_start_and_end() {
    let e = env();
    e.start(A, 0, "kiln-1");
    e.prompt(A, 1, "gone");
    e.kiln(A, 2, &KilnEvent::TerminalExited { code: Some(0) });
    let index = e.index();
    let sessions = sessions_of(&index, "kiln-1").unwrap();
    fs::remove_file(e.log(A)).unwrap();

    let got = timeline(&index, &e.dirs, &[], &sessions).unwrap().entries;
    assert_eq!(lines(&got), ["a: started", "a: ended"]);
}

#[test]
fn decisions_are_asked_and_answered() {
    let e = env();
    e.start(A, 0, "kiln-1");
    let store = CardStore::new(e.dirs.cards_file());
    let mut card = Card::new(CardKind::Decision, "Which way?", workspace_key_of(&e.ws));
    card.session = Some(SessionId::parse(A).unwrap());
    card.meta = json!({"type": DECISION_META});
    card.created = at(1);
    card.options = vec![CardOption {
        key: "l".into(),
        label: "Left".into(),
        gives: None,
        gets: None,
        effect: None,
        recommended: false,
    }];
    store.append_created(&card).unwrap();
    store
        .append_answered(&card.id, "l", Some("for now"), at(3))
        .unwrap();
    e.prompt(A, 2, "meanwhile");

    assert_eq!(
        lines(&e.timeline("kiln-1"))[1..],
        [
            "a: asked Which way?",
            "a: prompt meanwhile",
            "a: answered Left: for now",
        ]
    );
}

#[test]
fn prompts_are_clipped_and_only_the_newest_entries_stay() {
    let e = env();
    e.start(A, 0, "kiln-1");
    for n in 0..MAX_ENTRIES {
        e.prompt(A, 1 + n as i64, &"é".repeat(PROMPT_CHARS + 1));
    }
    let got = e.timeline("kiln-1");
    assert_eq!(got.len(), MAX_ENTRIES);
    let TimelineKind::Prompt { text } = &got[0].kind else {
        panic!("the start is the one dropped");
    };
    assert_eq!(text.chars().count(), PROMPT_CHARS + 1);
}

#[test]
fn a_tracker_reads_only_what_was_appended_and_ids_hold() {
    let e = env();
    e.start(A, 0, "kiln-1");
    e.prompt(A, 1, "one");
    e.edit(A, 2, "a.rs");
    let mut index = Index::open(&e.ws, &e.dirs).unwrap();
    index.sync_sessions(&e.dirs, &[]).unwrap();
    let sessions = sessions_of(&index, "kiln-1").unwrap();
    let mut tracker = TimelineTracker::default();
    let first = tracker.refresh(&index, &e.dirs, &[], &sessions).unwrap();

    e.edit(A, 3, "b.rs");
    e.prompt(A, 4, "two");
    let then = tracker.refresh(&index, &e.dirs, &[], &sessions).unwrap();
    let ids = |t: &Timeline| t.entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&then)[..3], ids(&first)[..]);
    assert_eq!(then.entries.len(), 4);
    assert_eq!(
        then,
        timeline(&index, &e.dirs, &[], &sessions).unwrap(),
        "as read at once"
    );
}

#[test]
fn an_unreadable_log_is_named_and_the_others_are_read() {
    let e = env();
    e.start(A, 0, "kiln-1");
    e.start(B, 1, "kiln-1");
    e.prompt(B, 2, "still here");
    let mut index = Index::open(&e.ws, &e.dirs).unwrap();
    index.sync_sessions(&e.dirs, &[]).unwrap();
    let sessions = sessions_of(&index, "kiln-1").unwrap();
    fs::remove_file(e.log(A)).unwrap();
    fs::create_dir(e.log(A)).unwrap();
    let got = timeline(&index, &e.dirs, &[], &sessions).unwrap();
    assert_eq!(got.unreadable, [A]);
    assert_eq!(got.entries.len(), 3, "both starts and the prompt");
}
