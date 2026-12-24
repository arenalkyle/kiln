//! A Ghost's step against a fake `claude` that records its arguments and plays a stream.

#![allow(clippy::unwrap_used)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kiln_core::accounts::First;
use kiln_core::cards::{Card, CardKind, CardStore, DECISION_META};
use kiln_core::ghost::run::{
    Job, Limits, Outcome, Prompt, Step, StepResult, parse_report, run_step,
};
use kiln_core::ghost::{self, answer_prompt, prepare_work};
use kiln_core::session::{SessionId, is_ghost};
use kiln_core::settings::{Repo, Settings};
use kiln_core::ticket::{AGENT_READY_LABEL, Ticket, allow_agent_ready, create_ticket};
use kiln_core::{Dirs, Workspace};
use serde_json::{Value, json};

struct Env {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    settings: Settings,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("app data"));
        let bin = tmp.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let claude = fake_claude(&bin);
        let settings = Settings {
            agent_command: format!("\"{}\" --dangerously-skip-permissions", claude.display()),
            ..Settings::default()
        };
        fs::create_dir_all(tmp.path().join("first")).unwrap();
        fs::write(
            tmp.path().join("first").join("settings.json"),
            json!({
                "permissions": {"deny": ["Read(secret)"], "allow": ["Bash"]},
                "enabledPlugins": {"x@y": true},
            })
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(tmp.path().join("tree")).unwrap();
        Self {
            tmp,
            ws,
            dirs,
            settings,
        }
    }

    fn bin(&self, file: &str) -> PathBuf {
        self.tmp.path().join("bin").join(file)
    }

    fn plays(&self, events: &[Value]) {
        let text: String = events.iter().map(|e| format!("{e}\n")).collect();
        fs::write(self.bin("stream.jsonl"), text).unwrap();
    }

    fn step(&self, prompt: Prompt) -> Step {
        Step {
            ticket: "kiln-1".into(),
            worktree: self.tmp.path().join("tree"),
            repo: Repo::default(),
            account: None,
            job: Job::Build,
            prompt,
            id: Some(SessionId::generate()),
            first_account: Some(First::named(self.tmp.path().join("first"))),
        }
    }

    fn run(&self, step: &Step, limits: Limits, stop: &AtomicBool) -> StepResult {
        let hook = self.tmp.path().join("kiln-hook");
        run_step(
            &self.ws,
            &self.dirs,
            &self.settings,
            &hook,
            step,
            limits,
            stop,
        )
        .unwrap()
    }

    fn task(&self) -> StepResult {
        let step = self.step(Prompt::Task("do it".into()));
        self.run(&step, Limits::default(), &AtomicBool::new(false))
    }

    fn cards(&self) -> Vec<Card> {
        CardStore::new(self.dirs.cards_file()).load().unwrap().cards
    }

    fn card(&self, id: &str) -> Card {
        self.cards().into_iter().find(|c| c.id == id).unwrap()
    }

    fn log(&self, id: &SessionId) -> String {
        fs::read_to_string(self.dirs.events_dir().join(format!("{id}.jsonl"))).unwrap()
    }
}

#[cfg(windows)]
fn fake_claude(bin: &Path) -> PathBuf {
    let path = bin.join("claude.cmd");
    fs::write(
        &path,
        "@echo off\r\necho %*>\"%~dp0args.txt\"\r\nfindstr \"^\" >\"%~dp0prompt.txt\"\r\n\
         type \"%~dp0stream.jsonl\"\r\nif exist \"%~dp0hang\" ping -n 120 127.0.0.1 >nul\r\n",
    )
    .unwrap();
    path
}

#[cfg(unix)]
fn fake_claude(bin: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join("claude");
    fs::write(
        &path,
        "#!/bin/sh\nd=$(dirname \"$0\")\necho \"$@\" >\"$d/args.txt\"\ncat >\"$d/prompt.txt\"\n\
         cat \"$d/stream.jsonl\"\nif [ -f \"$d/hang\" ]; then sleep 120; fi\n",
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn init(mode: &str) -> Value {
    json!({"type": "system", "subtype": "init", "permissionMode": mode})
}

fn result(text: &str, denials: Value) -> Value {
    json!({
        "type": "result", "subtype": "success", "is_error": false, "result": text,
        "permission_denials": denials, "usage": {"output_tokens": 300},
    })
}

const DONE: &str = r#"{"done": true, "title": "fix: typo", "body": "Fixed.", "problems": []}"#;
const NOT_DONE: &str = r#"{"done": false, "title": "", "body": "", "problems": ["too big"]}"#;

#[test]
fn a_done_step_is_a_ghost_session_that_never_skips_permissions() {
    let e = Env::new();
    e.plays(&[
        init("auto"),
        json!({"type": "assistant", "message": {"usage": {
            "input_tokens": 2, "cache_creation_input_tokens": 10, "cache_read_input_tokens": 100}}}),
        result(DONE, json!([])),
    ]);
    let ran = e.task();
    let Outcome::Done(report) = &ran.outcome else {
        panic!("{:?}", ran.outcome);
    };
    assert_eq!(report.title, "fix: typo");
    assert_eq!(ran.first_request_tokens, Some(112));
    assert_eq!(ran.output_tokens, Some(300));
    assert!(e.cards().is_empty());
    assert!(is_ghost(&e.dirs, &ran.session));
    let log = e.log(&ran.session);
    assert!(log.contains("session_ghost") && log.contains("ghost step over"));

    let args = fs::read_to_string(e.bin("args.txt")).unwrap();
    for part in [
        "-p",
        "stream-json",
        "--permission-mode auto",
        "--permission-prompts none",
        "--strict-mcp-config",
        "--setting-sources",
        "--plugin-dir",
        &format!("--session-id {}", ran.conversation),
    ] {
        assert!(args.contains(part), "{part} in {args}");
    }
    assert!(
        !args.contains("dangerously") && !args.contains("bypass"),
        "{args}"
    );
    let prompt = fs::read_to_string(e.bin("prompt.txt")).unwrap();
    assert!(prompt.starts_with("/kiln:ghost do it"), "{prompt}");

    let settings = fs::read_dir(e.dirs.agent_dir())
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("ghost-settings")
        })
        .unwrap();
    let settings: Value =
        serde_json::from_str(&fs::read_to_string(settings.path()).unwrap()).unwrap();
    assert_eq!(settings["permissions"], json!({"deny": ["Read(secret)"]}));
    assert!(settings["hooks"]["PreToolUse"].is_array());
    assert!(settings.get("statusLine").is_none() && settings.get("enabledPlugins").is_none());
}

#[test]
fn an_open_card_blocks_and_its_answer_resumes_the_conversation() {
    let e = Env::new();
    e.plays(&[init("auto"), result(NOT_DONE, json!([]))]);
    let step = e.step(Prompt::Task("do it".into()));
    let mut card = Card::new(CardKind::Decision, "Which way?", "ws");
    card.session = step.id.clone();
    card.meta = json!({ "type": DECISION_META });
    let store = CardStore::new(e.dirs.cards_file());
    store.append_created(&card).unwrap();
    let ran = e.run(&step, Limits::default(), &AtomicBool::new(false));
    assert_eq!(ran.outcome, Outcome::Blocked(vec![card.id.clone()]));
    assert_eq!(e.cards().len(), 1);

    assert_eq!(answer_prompt(&e.card(&card.id)), None);
    store
        .append_answered(
            &card.id,
            "other",
            Some("left"),
            kiln_core::time::OffsetDateTime::now_utc(),
        )
        .unwrap();
    let (text, allow) = answer_prompt(&e.card(&card.id)).unwrap();
    assert!(text.contains("left") && allow.is_empty(), "{text}");

    e.plays(&[init("auto"), result(DONE, json!([]))]);
    let resumed = e.step(Prompt::Resume {
        conversation: ran.conversation.clone(),
        text,
        allow: vec!["Bash(git log)".into()],
    });
    let again = e.run(&resumed, Limits::default(), &AtomicBool::new(false));
    assert!(matches!(again.outcome, Outcome::Done(_)));
    assert_eq!(again.conversation, ran.conversation);
    let args = fs::read_to_string(e.bin("args.txt")).unwrap();
    assert!(
        args.contains(&format!("--resume {}", ran.conversation)),
        "{args}"
    );
    assert!(
        args.contains("--allowedTools") && !args.contains("--session-id"),
        "{args}"
    );
}

#[test]
fn a_refusal_becomes_a_card_only_the_user_can_allow() {
    let e = Env::new();
    let denials = json!([
        {"tool_name": "Bash", "tool_input": {"command": "git log -1"}},
        {"tool_name": "Bash", "tool_input": {"command": "rm *"}},
    ]);
    e.plays(&[init("auto"), result(NOT_DONE, denials)]);
    let ran = e.task();
    let Outcome::Blocked(cards) = &ran.outcome else {
        panic!("{:?}", ran.outcome);
    };
    let card = e.card(&cards[0]);
    assert!(card.urgent && ghost::is_permission_request(&card));
    assert!(card.body_md.contains("git log -1"));

    let answer = |by_agent| {
        kiln_core::drift::answer_card(&e.ws, &e.dirs, &card.id, ghost::YES, None, by_agent)
    };
    assert!(answer(true).is_err());
    answer(false).unwrap();
    let (text, allow) = answer_prompt(&e.card(&card.id)).unwrap();
    assert!(text.contains("git log -1"), "{text}");
    assert_eq!(
        allow,
        ["Bash(git log -1)"],
        "no rule wider than what was asked"
    );
}

fn stuck(e: &Env, id: &str) {
    let card = e.card(id);
    assert!(card.urgent);
    assert_eq!(card.meta["type"], ghost::STUCK_META);
}

#[test]
fn what_cannot_be_read_becomes_a_card() {
    let e = Env::new();
    fs::write(e.bin("stream.jsonl"), "not json\n{\"type\":\"nothing\"}\n").unwrap();
    let Outcome::Failed { card, .. } = e.task().outcome else {
        panic!("garbage");
    };
    stuck(&e, &card);

    e.plays(&[init("auto"), result("I am done!", json!([]))]);
    let Outcome::Failed { card, why } = e.task().outcome else {
        panic!("no object");
    };
    assert!(why.contains("JSON"), "{why}");
    stuck(&e, &card);

    e.plays(&[init("auto"), result(NOT_DONE, json!([]))]);
    let Outcome::NotDone { card, report } = e.task().outcome else {
        panic!("not done");
    };
    assert_eq!(report.problems, ["too big"]);
    stuck(&e, &card);
}

#[test]
fn without_auto_mode_the_step_ends_with_a_card() {
    let e = Env::new();
    e.plays(&[init("default")]);
    fs::write(e.bin("hang"), "").unwrap();
    let step = e.step(Prompt::Task("do it".into()));
    let limits = Limits {
        grace: Duration::from_millis(200),
        ..Limits::default()
    };
    let start = Instant::now();
    let ran = e.run(&step, limits, &AtomicBool::new(false));
    assert!(start.elapsed() < Duration::from_secs(60));
    let Outcome::NoAutoMode { card } = ran.outcome else {
        panic!("{:?}", ran.outcome);
    };
    stuck(&e, &card);
}

#[test]
fn stop_and_the_time_limit_kill_the_process_and_its_children() {
    let e = Env::new();
    e.plays(&[init("auto")]);
    fs::write(e.bin("hang"), "").unwrap();
    let grace = Duration::from_millis(200);

    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let setter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        flag.store(true, Ordering::Relaxed);
    });
    let step = e.step(Prompt::Task("do it".into()));
    let start = Instant::now();
    let limits = Limits {
        grace,
        ..Limits::default()
    };
    let ran = e.run(&step, limits, &stop);
    setter.join().unwrap();
    assert_eq!(ran.outcome, Outcome::Stopped);
    assert!(start.elapsed() < Duration::from_secs(60));
    assert!(e.cards().is_empty());
    assert!(e.log(&ran.session).contains("stopped"));

    let step = e.step(Prompt::Task("do it".into()));
    let limits = Limits {
        step: Duration::from_millis(500),
        grace,
    };
    let ran = e.run(&step, limits, &AtomicBool::new(false));
    let Outcome::TimedOut { card } = ran.outcome else {
        panic!("{:?}", ran.outcome);
    };
    stuck(&e, &card);
}

#[test]
fn a_fourth_round_of_fixing_asks_instead() {
    let e = Env::new();
    let mut step = e.step(Prompt::Task("fix".into()));
    step.job = Job::Fix(4);
    let ran = e.run(&step, Limits::default(), &AtomicBool::new(false));
    let Outcome::TooManyRounds { card } = ran.outcome else {
        panic!("{:?}", ran.outcome);
    };
    stuck(&e, &card);
    assert!(!e.bin("args.txt").exists());
}

#[test]
fn the_report_is_the_last_object_and_its_body_is_cut() {
    let body = "word ".repeat(200);
    let text = format!("```json\n{{\"done\": true, \"body\": \"{body}\", \"x\": {{}}}}\n```");
    let report = parse_report(&text).unwrap();
    assert_eq!(report.body.split_whitespace().count(), 120);
    assert_eq!(parse_report("{\"other\": 1}"), None);
    assert_eq!(parse_report("done"), None);
}

fn gitconfig() -> &'static Path {
    static CFG: OnceLock<PathBuf> = OnceLock::new();
    CFG.get_or_init(|| {
        let cfg = tempfile::tempdir().unwrap().keep().join("gitconfig");
        fs::write(
            &cfg,
            "[user]\n\tname = Test\n\temail = test@example.test\n[init]\n\tdefaultBranch = main\n\
             [commit]\n\tgpgsign = false\n",
        )
        .unwrap();
        kiln_core::git::set_extra_env(vec![
            (OsString::from("GIT_CONFIG_GLOBAL"), cfg.clone().into()),
            (OsString::from("GIT_CONFIG_NOSYSTEM"), "1".into()),
        ]);
        cfg
    })
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", gitconfig())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[test]
fn work_is_prepared_only_for_an_allowed_ticket() {
    gitconfig();
    let mut e = Env::new();
    let repo = e.tmp.path().join("project");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("CLAUDE.md"), "rules\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "start"]);
    e.settings.repos = vec![Repo {
        name: "app".into(),
        path: repo,
        ..Repo::default()
    }];
    e.settings.save_to(&e.dirs).unwrap();

    let parent = create_ticket(&e.ws, "Big thing", None).unwrap();
    let child = create_ticket(&e.ws, "Fix the typo", Some(&parent.id)).unwrap();
    let edit = |t: &Ticket, repo: Option<&str>, body: &str, labels: &[&str]| {
        let path = e.ws.tickets_dir().join(format!("{}.md", t.id));
        let mut t = Ticket::read(&path).unwrap();
        t.repo = repo.map(str::to_owned);
        t.labels = labels.iter().map(|l| (*l).to_owned()).collect();
        t.set_body(body);
        t.save(&path).unwrap();
        t
    };
    edit(&parent, Some("app"), "Make it shine.\n\nMore.\n", &[]);
    let child = edit(&child, None, "One line.\n", &[AGENT_READY_LABEL]);
    let id = child.id.to_string();

    let prepare = || prepare_work(&e.ws, &e.dirs, &e.settings, &id, None);
    assert!(prepare().is_err(), "the label alone allows nothing");
    allow_agent_ready(&e.dirs, &e.ws, &child).unwrap();
    let work = prepare().unwrap();
    assert!(work.worktree.path.join("CLAUDE.md").is_file());
    assert_eq!(work.worktree.branch, format!("ghost/{id}-fix-the-typo"));
    assert_eq!(work.account, None);
    for part in ["Fix the typo", "One line.", "Make it shine.", "CLAUDE.md"] {
        assert!(work.task.contains(part), "{part} in {}", work.task);
    }
    assert!(!work.task.contains("More."));
}
