use serde_json::{Value, json};

use super::*;
use crate::checks::{CheckKind, Counts};
use crate::events::parse_line;

const PASS: &str = include_str!("../checks/fixtures/cargo_test_pass.txt");
const FAIL: &str = include_str!("../checks/fixtures/cargo_test_fail.txt");
const COMPILE: &str = include_str!("../checks/fixtures/cargo_compile.txt");

struct Log {
    tracker: DigestTracker,
    at: u32,
}

impl Log {
    fn new() -> Self {
        Self::with(Vec::new())
    }

    fn with(entries: Vec<CheckEntry>) -> Self {
        Self {
            tracker: DigestTracker::new("/work/repo", entries),
            at: 0,
        }
    }

    fn send(&mut self, mut payload: Value) -> &mut Self {
        self.at += 1;
        if payload.get("cwd").is_none() {
            payload["cwd"] = json!("/work/repo");
        }
        let line = json!({
            "v": 1,
            "ts": format!("2026-12-23T10:{:02}:{:02}Z", self.at / 60, self.at % 60),
            "session": "s",
            "payload": payload,
        });
        self.tracker.push(&parse_line(&line.to_string()).unwrap());
        self.tracker.poll();
        self
    }

    fn pre(&mut self, command: &str) -> &mut Self {
        self.send(json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
            "tool_use_id": command, "tool_input": {"command": command}}))
    }

    fn post(&mut self, command: &str, response: Value) -> &mut Self {
        self.send(
            json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
            "tool_use_id": command, "tool_input": {"command": command},
            "tool_response": response}),
        )
    }

    fn ran(&mut self, command: &str, stdout: &str) -> &mut Self {
        self.pre(command).post(
            command,
            json!({"stdout": stdout, "stderr": "", "interrupted": false}),
        )
    }

    fn failed(&mut self, command: &str, output: &str) -> &mut Self {
        self.pre(command)
            .send(json!({"hook_event_name": "PostToolUseFailure",
            "tool_name": "Bash", "tool_use_id": command,
            "tool_input": {"command": command},
            "error": format!("Exit code 101\n{output}"), "is_interrupt": false}))
    }

    fn edit(&mut self, path: &str, agent: Option<&str>) -> &mut Self {
        let mut p = json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
            "tool_input": {"file_path": path}});
        if let Some(agent) = agent {
            p["agent_id"] = json!(agent);
        }
        self.send(p)
    }

    fn checks(&self) -> Vec<CheckRun> {
        self.tracker.digest().checks
    }

    fn last(&self) -> CheckRun {
        self.checks().remove(0)
    }
}

fn outcomes(command: &str, stdout: &str) -> Vec<Outcome> {
    Log::new()
        .ran(command, stdout)
        .checks()
        .iter()
        .rev()
        .map(|c| c.outcome)
        .collect()
}

fn failures(command: &str, output: &str) -> Vec<Outcome> {
    Log::new()
        .failed(command, output)
        .checks()
        .iter()
        .rev()
        .map(|c| c.outcome)
        .collect()
}

#[test]
fn a_passing_and_a_failing_cargo_test() {
    let mut log = Log::new();
    log.ran("cargo test", PASS);
    let run = log.last();
    assert_eq!((run.outcome, run.kind), (Outcome::Pass, CheckKind::Test));
    assert_eq!(run.scope, "repo/*");
    assert_eq!(
        run.counts,
        Some(Counts {
            passed: 5,
            failed: 0,
            skipped: 1
        })
    );
    assert!(run.duration.is_some() && run.ended.is_some());
    log.failed("cargo test", FAIL);
    assert_eq!(log.last().outcome, Outcome::Fail);
    assert_eq!(log.checks().len(), 2);
}

#[test]
fn pipes_and_chains_never_invent_a_pass() {
    use Outcome::{Fail, Pass, Unseen};
    assert_eq!(
        outcomes("cargo test | tail -3", "running 2 tests"),
        [Unseen]
    );
    assert_eq!(outcomes("cargo test 2>&1 | tail -30", PASS), [Pass]);
    assert_eq!(outcomes("cargo test 2>&1 | tail -30", FAIL), [Fail]);
    assert_eq!(outcomes("cargo test 2>&1 | tail", COMPILE), [Fail]);
    assert_eq!(outcomes("cargo test 2>&1 | head -5", PASS), [Unseen]);
    assert_eq!(outcomes("cargo test 2>/dev/null; echo", PASS), [Unseen]);
    assert_eq!(
        outcomes("cargo test 2>&1 | grep 'test result'", PASS),
        [Unseen]
    );
    assert_eq!(outcomes("cargo test | grep 'test result'", PASS), [Pass]);
    assert_eq!(outcomes("cargo test || true", ""), [Unseen]);
    assert_eq!(outcomes("cargo test || true", FAIL), [Fail]);
    assert_eq!(outcomes("cargo test; echo done", "done"), [Unseen]);
    assert_eq!(outcomes("cargo test > out.txt; echo", PASS), [Unseen]);
    assert_eq!(outcomes("cargo test && echo ok", "ok"), [Pass]);
    assert_eq!(
        outcomes("cargo test -p a && cargo test -p b", PASS),
        [Pass, Pass]
    );
    assert_eq!(
        outcomes("cargo test -p a; cargo test -p b", PASS),
        [Unseen, Pass]
    );
    assert_eq!(
        failures("cargo build && cargo test", COMPILE),
        [Unseen, Unseen]
    );
    assert_eq!(failures("npm run build && npm test", ""), [Unseen, Unseen]);
    assert_eq!(failures("cd sub && cargo test", ""), [Fail]);
    assert_eq!(
        outcomes("cat > n <<EOF\ncargo test\nEOF", ""),
        Vec::<Outcome>::new()
    );
    assert_eq!(
        outcomes("cargo test", "test result: FAILED. 1 passed; 1 failed;"),
        [Fail]
    );
}

#[test]
fn interrupted_timed_out_and_excused_runs_are_not_passes() {
    let mut log = Log::new();
    log.pre("cargo test")
        .post("cargo test", json!({"stdout": "", "interrupted": true}));
    assert_eq!(log.last().outcome, Outcome::Stopped);
    log.pre("npm test && grep x f").post(
        "npm test && grep x f",
        json!({"stdout": "", "returnCodeInterpretation": "No matches found"}),
    );
    assert_eq!(log.last().outcome, Outcome::Unseen);
    log.pre("cargo test -q")
        .send(json!({"hook_event_name": "Stop"}));
    assert_eq!(log.last().outcome, Outcome::Unseen);
    let before = log.checks().len();
    log.pre("cargo build")
        .send(
            json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash",
            "tool_input": {"command": "cargo build"}}),
        )
        .send(json!({"hook_event_name": "Stop"}));
    assert_eq!(log.checks().len(), before, "a refused call did not run");
}

#[test]
fn a_call_without_an_end_is_running() {
    let mut log = Log::new();
    log.pre("cargo test");
    assert_eq!(log.last().outcome, Outcome::Running);
}

fn background(log: &mut Log, command: &str, output: &Path) {
    log.pre(command).post(
        command,
        json!({"stdout": "", "stderr": "", "interrupted": false,
            "backgroundTaskId": "t1", "backgroundOutputPath": output}),
    );
}

fn stop(log: &mut Log, listed: bool) {
    let tasks = if listed {
        json!([{"id": "t1", "status": "running"}])
    } else {
        json!([])
    };
    log.send(json!({"hook_event_name": "Stop", "background_tasks": tasks}));
}

#[test]
fn background_runs_wait_for_the_whole_output() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("t1.output");
    let first = "test result: ok. 2 passed; 0 failed; 0 ignored;\n";
    fs::write(&out, first).unwrap();

    let mut log = Log::new();
    background(&mut log, "cargo test", &out);
    assert_eq!(log.last().outcome, Outcome::Running);
    stop(&mut log, true);
    assert_eq!(
        log.last().outcome,
        Outcome::Running,
        "more suites may follow"
    );
    fs::write(&out, format!("{PASS}\n[exited with code 0]\n")).unwrap();
    log.tracker.poll();
    assert_eq!(log.last().outcome, Outcome::Pass);
    assert_eq!(log.last().counts.unwrap().passed, 5);

    for (text, listed, outcome) in [
        (first.to_owned(), false, Outcome::Unseen),
        ("running".to_owned(), false, Outcome::Unseen),
        (
            format!("{first}\n[exited with code 101]\n"),
            true,
            Outcome::Fail,
        ),
        (
            "test result: FAILED. 0 passed; 1 failed;".to_owned(),
            true,
            Outcome::Fail,
        ),
    ] {
        fs::write(&out, &text).unwrap();
        let mut log = Log::new();
        background(&mut log, "cargo test", &out);
        stop(&mut log, listed);
        assert_eq!(log.last().outcome, outcome, "{text}");
    }

    fs::write(&out, first).unwrap();
    let mut log = Log::new();
    background(&mut log, "cargo test", &out);
    log.send(json!({"hook_event_name": "SessionEnd"}));
    assert_eq!(log.last().outcome, Outcome::Unseen, "half a run at the end");

    let mut log = Log::new();
    background(&mut log, "cargo test", &out);
    log.send(
        json!({"hook_event_name": "PostToolUse", "tool_name": "TaskStop",
        "tool_input": {"task_id": "t1"}}),
    );
    assert_eq!(log.last().outcome, Outcome::Stopped);

    let mut log = Log::new();
    background(&mut log, "cargo test", &tmp.path().join("gone"));
    assert_eq!(log.last().outcome, Outcome::Unseen);
}

#[test]
fn large_output_is_read_from_its_end() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("full.txt");
    let filler = "x\n".repeat(40_000);
    fs::write(&out, format!("{filler}{PASS}")).unwrap();
    let response = json!({"stdout": "", "persistedOutputPath": out});
    let mut log = Log::new();
    log.pre("cargo test").post("cargo test", response.clone());
    assert_eq!(log.last().outcome, Outcome::Pass, "its own exit");
    assert_eq!(log.last().counts, None, "the start was not read");
    log.pre("cargo test | tail -999")
        .post("cargo test | tail -999", response);
    assert_eq!(log.last().outcome, Outcome::Unseen);
}

#[test]
fn edits_and_checkouts_make_a_run_out_of_date() {
    let mut log = Log::new();
    log.edit("/work/repo/early.rs", None)
        .ran("cargo test", PASS);
    assert_eq!(log.last().changed_after, 0);
    log.edit("/work/repo/a.rs", None)
        .edit("/work/repo/a.rs", None)
        .edit("/work/repo/b.rs", Some("agent-1"))
        .edit("/elsewhere/c.rs", None);
    assert_eq!(log.last().changed_after, 2);
    assert_eq!(log.last().outcome, Outcome::Pass, "the result stays");

    log.ran("cargo test", PASS);
    log.ran("git status && git -C /elsewhere pull", "");
    assert_eq!(log.last().changed_after, 0);
    log.ran("git checkout main", "");
    assert_eq!(log.last().changed_after, 1);

    log.ran("git checkout x && cargo test", PASS);
    assert_eq!(log.last().changed_after, 0);
    log.ran("cargo test -q && git stash", PASS);
    assert_eq!(log.last().changed_after, 1);
}

#[test]
fn changes_while_a_run_is_under_way_count() {
    let response = json!({"stdout": PASS});
    let mut log = Log::new();
    log.pre("cargo test")
        .edit("/work/repo/a.rs", None)
        .post("cargo test", response.clone());
    assert_eq!(log.last().changed_after, 1);
    assert_eq!(log.checks().len(), 1);
    log.pre("cargo test -q")
        .ran("git checkout main", "")
        .post("cargo test -q", response);
    assert_eq!(log.last().changed_after, 1);
}

#[test]
fn a_failure_that_may_be_another_commands_is_unseen() {
    use Outcome::{Pass, Unseen};
    assert_eq!(failures("cargo test; grep nomatch f", ""), [Unseen]);
    assert_eq!(failures("cargo test && ./deploy.sh", ""), [Unseen]);
    assert_eq!(failures("cargo test && ./deploy.sh", PASS), [Pass]);
    assert_eq!(outcomes("ruff check --exit-zero", ""), [Unseen]);
}

#[test]
fn workspace_entries_and_scope_folders() {
    let entry = CheckEntry {
        words: vec!["just".into(), "ci".into()],
        kind: CheckKind::Test,
    };
    let mut log = Log::with(vec![entry]);
    log.ran("cd crates/core && just ci", "");
    assert_eq!(log.last().outcome, Outcome::Pass);
    assert_eq!(log.last().scope, "repo/crates/core/*");
}

#[test]
fn the_folder_is_the_one_before_the_call() {
    let command = "cd good && cargo test";
    let mut log = Log::new();
    log.pre(command).send(
        json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
        "tool_use_id": command, "tool_input": {"command": command},
        "cwd": "/work/repo/good", "tool_response": {"stdout": ""}}),
    );
    assert_eq!(log.last().scope, "repo/good/*");
}

#[test]
fn refresh_reads_only_new_lines() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("s.jsonl");
    let line = |name: &str| {
        let payload = json!({"hook_event_name": name, "tool_name": "PowerShell",
            "tool_input": {"command": "cargo build"}, "cwd": "/work/repo",
            "tool_response": {"stdout": ""}});
        format!(
            "{}\n",
            json!({"v": 1, "ts": "2026-12-23T10:00:00Z", "session": "s", "payload": payload})
        )
    };
    let mut cache = DigestCache::default();
    fs::write(&log, line("PreToolUse")).unwrap();
    let t = cache.refreshed("s", &log, "/work/repo", &[]).unwrap();
    assert_eq!(t.digest().checks[0].outcome, Outcome::Running);
    let both = line("PreToolUse") + &line("PostToolUse");
    fs::write(&log, both).unwrap();
    let t = cache.refreshed("s", &log, "/work/repo", &[]).unwrap();
    assert_eq!(t.digest().checks.len(), 1);
    assert_eq!(t.digest().checks[0].outcome, Outcome::Pass);
    assert!(!t.is_ended());
    cache.retain(|_| false);
}
