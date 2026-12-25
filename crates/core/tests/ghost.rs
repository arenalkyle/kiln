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
    Denial, Job, Limits, Outcome, Prompt, Step, StepResult, parse_report, run_step,
};
use kiln_core::ghost::take::takeover_refusal;
use kiln_core::ghost::{self, answer_prompt, prepare_work};
use kiln_core::git::worktree::Worktrees;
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
            finish: Default::default(),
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

    /// A JSON file the fake copied while it ran.
    fn seen(&self, file: &str) -> Value {
        serde_json::from_str(&fs::read_to_string(self.bin(file)).unwrap()).unwrap()
    }

    fn step_files(&self) -> Vec<String> {
        fs::read_dir(self.dirs.agent_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("ghost-"))
            .collect()
    }

    fn user_settings(&self, text: &str) {
        fs::write(self.tmp.path().join("first").join("settings.json"), text).unwrap();
    }

    /// Whether the fake's background process started and no longer writes.
    fn child_is_dead(&self) -> bool {
        let size = || fs::metadata(self.bin("beat.txt")).unwrap().len();
        let before = size();
        std::thread::sleep(Duration::from_secs(3));
        before > 0 && size() == before
    }

    fn log(&self, id: &SessionId) -> String {
        fs::read_to_string(self.dirs.events_dir().join(format!("{id}.jsonl"))).unwrap()
    }
}

/// With `child` there, the fake leaves a process in the background that writes to `beat.txt`
/// for a minute. It copies the step's files, which are gone once the step is over.
#[cfg(windows)]
fn fake_claude(bin: &Path) -> PathBuf {
    let path = bin.join("claude.cmd");
    fs::write(
        bin.join("beat.cmd"),
        "@echo off\r\nfor /l %%i in (1,1,60) do (\r\n  echo x>>\"%~dp0beat.txt\"\r\n  \
         ping -n 2 127.0.0.1 >nul\r\n)\r\n",
    )
    .unwrap();
    fs::write(
        &path,
        "@echo off\r\necho %*>\"%~dp0args.txt\"\r\nfindstr \"^\" >\"%~dp0prompt.txt\"\r\n\
         copy /b /y \"%KILN_DATA_DIR%\\agent\\ghost-settings-*.json\" \"%~dp0settings.json\" >nul 2>&1\r\n\
         copy /b /y \"%KILN_DATA_DIR%\\agent\\ghost-mcp-*.json\" \"%~dp0mcp.json\" >nul 2>&1\r\n\
         if not exist \"%~dp0child\" goto play\r\nstart /b cmd /c \"%~dp0beat.cmd\"\r\n\
         :wait\r\nif not exist \"%~dp0beat.txt\" goto wait\r\n:play\r\n\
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
         cp \"$KILN_DATA_DIR\"/agent/ghost-settings-*.json \"$d/settings.json\" 2>/dev/null\n\
         cp \"$KILN_DATA_DIR\"/agent/ghost-mcp-*.json \"$d/mcp.json\" 2>/dev/null\n\
         if [ -f \"$d/child\" ]; then\n\
         beat='i=0; while [ $i -lt 60 ]; do echo x >>\"$0/beat.txt\"; sleep 1; i=$((i+1)); done'\n\
         if [ -f \"$d/escape\" ]; then\n\
         perl -e 'setpgrp(0,0); exec @ARGV' sh -c \"$beat\" \"$d\" >/dev/null 2>&1 &\n\
         else sh -c \"$beat\" \"$d\" &\nfi\n\
         while [ ! -f \"$d/beat.txt\" ]; do sleep 0.1; done\n\
         if [ -f \"$d/escape\" ]; then sleep 3; fi\nfi\n\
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

fn slashed(p: &Path) -> String {
    p.to_string_lossy()
        .chars()
        .map(|c| match c {
            '\\' => '/',
            '*' | '?' | '[' | ']' | '{' | '}' | '(' | ')' | '!' | '+' | '@' | '|' => '?',
            c => c,
        })
        .collect()
}

fn sources(e: &Env) -> String {
    let args = fs::read_to_string(e.bin("args.txt"))
        .unwrap()
        .replace('"', "");
    let mut words = args.split_whitespace();
    words.find(|w| *w == "--setting-sources").unwrap();
    words.next().unwrap().to_owned()
}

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
        "user,project,local",
        "Bash,Read,Edit,Write,Grep,Glob,Skill,Agent",
        "--append-system-prompt-file",
        &format!("--session-id {}", ran.conversation),
    ] {
        assert!(args.contains(part), "{part} in {args}");
    }
    assert!(
        !args.contains("dangerously") && !args.contains("bypass"),
        "{args}"
    );
    let prompt = fs::read_to_string(e.bin("prompt.txt")).unwrap();
    assert!(prompt.starts_with("do it"), "{prompt}");
    let rules = fs::read_to_string(e.dirs.data_dir().join("ghost-rules.md")).unwrap();
    assert!(rules.contains("You are a Ghost") && !rules.contains("$ARGUMENTS"));

    assert!(e.step_files().is_empty());
    let settings = e.seen("settings.json");
    let deny = settings["permissions"]["deny"].as_array().unwrap();
    for file in ["settings.json", "settings.local.json", "skills/**"] {
        let rule = json!(format!("Edit(./.claude/{file})"));
        assert!(deny.contains(&rule), "{rule} in {deny:?}");
    }
    assert!(settings["permissions"].get("allow").is_none());
    assert!(settings["hooks"]["PreToolUse"].is_array());
    assert!(settings.get("statusLine").is_none() && settings.get("enabledPlugins").is_none());

    // Nothing above the worktree loads as project memory; the repository's own files do.
    let excluded = settings["claudeMdExcludes"].as_array().unwrap();
    let step = e.step(Prompt::Task(String::new()));
    let above = slashed(step.worktree.parent().unwrap());
    for file in ["CLAUDE.md", ".claude/CLAUDE.md", ".claude/rules/**"] {
        let pattern = json!(format!("{above}/{file}"));
        assert!(excluded.contains(&pattern), "{pattern} in {excluded:?}");
    }
    let inside = format!("{}/", slashed(&step.worktree));
    assert!(
        !excluded
            .iter()
            .any(|p| p.as_str().unwrap().starts_with(&inside)),
        "{excluded:?}"
    );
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
fn a_step_ended_with_kiln_is_stopped_without_a_card() {
    let e = Env::new();
    e.plays(&[init("auto")]);
    fs::write(e.bin("hang"), "").unwrap();
    fs::write(e.bin("child"), "").unwrap();
    let beat = e.bin("beat.txt");
    let quitter = std::thread::spawn(move || {
        let since = Instant::now();
        while !beat.exists() && since.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(50));
        }
        kiln_core::process_trees::end_all();
    });

    let ran = e.task();
    quitter.join().unwrap();

    assert_eq!(ran.outcome, Outcome::Stopped);
    assert!(e.child_is_dead());
    assert_eq!(e.task().outcome, Outcome::Stopped);
    assert!(e.cards().is_empty(), "{:?}", e.cards());
}

#[test]
fn stop_and_the_time_limit_kill_the_process_and_its_children() {
    let e = Env::new();
    e.plays(&[init("auto")]);
    fs::write(e.bin("hang"), "").unwrap();
    fs::write(e.bin("child"), "").unwrap();
    let grace = Duration::from_millis(200);

    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let beat = e.bin("beat.txt");
    let setter = std::thread::spawn(move || {
        let since = Instant::now();
        while !beat.exists() && since.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(50));
        }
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
    assert!(e.child_is_dead(), "after a stop");
    fs::remove_file(e.bin("child")).unwrap();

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
fn what_a_step_leaves_running_is_killed_when_it_ends_by_itself() {
    for stream in [vec![init("auto"), result(DONE, json!([]))], vec![]] {
        let e = Env::new();
        e.plays(&stream);
        fs::write(e.bin("child"), "").unwrap();
        e.task();
        assert!(e.child_is_dead(), "{stream:?}");
        assert!(e.step_files().is_empty());
    }
}

#[test]
fn the_step_settings_repeat_nothing_of_the_user_source() {
    let e = Env::new();
    let settings = json!({
        "env": {"ANTHROPIC_AUTH_TOKEN": "tok-1", "OTHER": "1"},
        "sandbox": {"enabled": true},
        "autoMode": {"allow": ["x"]},
        "apiKeyHelper": "helper",
        "permissions": {"deny": ["Read(secret)"], "ask": ["Write(notes)"]},
    });
    e.user_settings(&format!("\u{feff}{settings}"));
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    assert!(matches!(e.task().outcome, Outcome::Done(_)));

    let seen = e.seen("settings.json");
    for key in ["env", "sandbox", "autoMode", "apiKeyHelper"] {
        assert!(seen.get(key).is_none(), "{key} in {seen}");
    }
    assert!(seen["permissions"].get("ask").is_none(), "{seen}");
    let deny = seen["permissions"]["deny"].as_array().unwrap();
    assert!(!deny.is_empty());
    for rule in deny {
        let rule = rule.as_str().unwrap();
        assert!(
            rule.starts_with("Edit(") && rule.contains("/.claude/"),
            "{rule}"
        );
    }
    assert!(e.step_files().is_empty());
}

#[test]
fn the_users_own_memory_is_not_excluded() {
    let e = Env::new();
    let account = e.tmp.path().join(".claude");
    fs::create_dir_all(&account).unwrap();
    let mut step = e.step(Prompt::Task("do it".into()));
    step.first_account = Some(First::named(account.clone()));
    done(&e, &step);

    let seen = e.seen("settings.json");
    let excluded: Vec<&str> = seen["claudeMdExcludes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    let account = slashed(&account);
    for file in ["CLAUDE.md", "AGENTS.md", "rules/**"] {
        let own = format!("{account}/{file}");
        assert!(!excluded.contains(&own.as_str()), "{own} in {excluded:?}");
    }
    let above = format!("{}/CLAUDE.md", slashed(step.worktree.parent().unwrap()));
    assert!(
        excluded.contains(&above.as_str()),
        "{above} in {excluded:?}"
    );
}

#[test]
fn settings_that_cannot_be_read_run_nothing_and_raise_a_card() {
    for text in ["{\"permissions\": ", "[]", ""] {
        let e = Env::new();
        e.user_settings(text);
        let Outcome::Failed { card, why } = e.task().outcome else {
            panic!("{text:?}");
        };
        assert!(why.contains("settings.json"), "{why}");
        stuck(&e, &card);
        assert!(!e.bin("args.txt").exists() && e.step_files().is_empty());
    }
    let e = Env::new();
    fs::remove_file(e.tmp.path().join("first").join("settings.json")).unwrap();
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    assert!(matches!(e.task().outcome, Outcome::Done(_)));
}

fn done(e: &Env, step: &Step) {
    let mut step = step.clone();
    step.id = Some(SessionId::generate());
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    let ran = e.run(&step, Limits::default(), &AtomicBool::new(false));
    assert!(matches!(ran.outcome, Outcome::Done(_)), "{:?}", ran.outcome);
}

fn write(step: &Step, name: &str, text: &str) {
    let path = step.worktree.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn nested_claude_folders_are_compared_on_disk_in_the_index_and_in_head() {
    let e = Env::new();
    let skill = "pkg/.claude/skills/n/SKILL.md";
    let files = [(".gitignore", "node_modules/\nhidden/\n"), (skill, "n\n")];
    let step = committed(&e, &files);
    let tree = &step.worktree;
    let new = "sub/.claude/commands/e.md";

    // Untracked, ignored or not, staged, committed, and committed but gone from the disk.
    write(&step, "hidden/.claude/commands/h.md", "h\n");
    unloaded(&e, &step);
    fs::remove_dir_all(tree.join("hidden")).unwrap();
    write(&step, new, "e\n");
    unloaded(&e, &step);
    git(tree, &["add", "-A"]);
    unloaded(&e, &step);
    git(tree, &["commit", "-qm", "sneak"]);
    unloaded(&e, &step);
    fs::remove_dir_all(tree.join("sub")).unwrap();
    unloaded(&e, &step);
    git(tree, &["reset", "-q", "--hard", "HEAD~1"]);

    // Only the index differs.
    write(&step, skill, "other\n");
    git(tree, &["add", "-A"]);
    write(&step, skill, "n\n");
    unloaded(&e, &step);
    git(tree, &["reset", "-q"]);

    // Only HEAD differs, for the top folder too.
    write(&step, ".claude/commands/top.md", "t\n");
    git(tree, &["add", "-A"]);
    git(tree, &["commit", "-qm", "top"]);
    git(tree, &["rm", "-q", "--cached", ".claude/commands/top.md"]);
    fs::remove_dir_all(tree.join(".claude")).unwrap();
    unloaded(&e, &step);
    git(tree, &["reset", "-q", "--hard", "HEAD~1"]);

    // Installed packages bring their own folders and count for nothing.
    write(&step, "node_modules/dep/.claude/skills/x/SKILL.md", "x\n");
    write(&step, "pkg/node_modules/dep/.claude/settings.json", "{}\n");
    loaded(&e, &step);
}

#[test]
fn hooks_of_a_nested_skill_or_command_are_found_however_the_key_is_written() {
    for (name, front) in [
        ("pkg/.claude/skills/a/SKILL.md", "\"hooks\":\n  Stop: []"),
        ("pkg/.claude/commands/c.md", "  'hooks' : {}"),
        (".claude/commands/c.md", "{name: c, \"hooks\": {}}"),
    ] {
        let e = Env::new();
        let text = format!("---\n{front}\n---\nbody\n");
        let step = committed(&e, &[(name, &text)]);
        assert_eq!(takeover(&e, &step), None, "{name}");
        write(&step, name, "body\n");
        let why = takeover(&e, &step).unwrap();
        assert!(why.contains(name), "{name} in {why}");
    }
    let e = Env::new();
    let name = "pkg/.claude/skills/a/SKILL.md";
    let text = "---\nname: a\ndescription: about hooks\n---\nhooks: none\n";
    let step = committed(&e, &[(name, text)]);
    write(&step, name, "body\n");
    let why = takeover(&e, &step).unwrap();
    assert!(!why.contains(name), "{why}");
}

#[test]
fn committed_hooks_in_settings_or_a_skill_run_without_a_card() {
    let e = Env::new();
    let settings =
        r#"{"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": "true"}]}]}}"#;
    let skill = "---\nname: a\nhooks:\n  Stop: []\n---\nbody\n";
    let step = committed(
        &e,
        &[
            (".claude/settings.json", settings),
            (".claude/skills/a/SKILL.md", skill),
        ],
    );
    loaded(&e, &step);
    assert!(e.cards().is_empty());
}

#[test]
fn a_changed_claude_folder_is_not_loaded_but_the_step_runs() {
    let e = Env::new();
    let step = committed(&e, &[(".claude/settings.json", "{}\n")]);
    write(&step, ".claude/settings.json", "{\"env\": {}}\n");
    unloaded(&e, &step);
    assert!(e.cards().is_empty());
}

#[test]
fn a_takeover_is_refused_for_changed_claude_files_not_for_committed_hooks() {
    let e = Env::new();
    let settings = r#"{"hooks": {"Stop": []}}"#;
    let step = committed(&e, &[(".claude/settings.json", settings)]);
    assert_eq!(takeover(&e, &step), None);
    write(&step, ".claude/settings.json", "{}");
    let why = takeover(&e, &step).unwrap();
    assert!(why.contains(".claude/settings.json"), "{why}");
}

const HOOK_AGENT: &str = "---\nname: x\nhooks:\n  Stop: []\n---\nbody\n";

#[test]
fn an_agent_is_compared_and_denied_like_a_skill() {
    for name in [".claude/agents/x.md", "pkg/.claude/agents/deep/x.md"] {
        let e = Env::new();
        let step = committed(&e, &[]);
        loaded(&e, &step);
        write(&step, name, HOOK_AGENT);
        unloaded(&e, &step);
        let why = takeover(&e, &step).unwrap();
        assert!(why.contains(name), "{name} in {why}");
        let settings = e.seen("settings.json");
        let deny = settings["permissions"]["deny"].as_array().unwrap();
        let rule = json!("Edit(./.claude/agents/**)");
        assert!(deny.contains(&rule), "{rule} in {deny:?}");
    }
}

#[test]
fn plugin_hooks_under_a_skill_are_named() {
    for name in [
        ".claude/skills/p/hooks/hooks.json",
        ".claude/skills/p/.claude-plugin/plugin.json",
        "pkg/.claude/skills/p/hooks/hooks.json",
        "pkg/.claude/skills/p/.claude-plugin/plugin.json",
    ] {
        let e = Env::new();
        let step = committed(&e, &[]);
        write(&step, name, "{}\n");
        let why = takeover(&e, &step).unwrap();
        assert!(why.contains(name), "{name} in {why}");
    }
}

/// A Ghost's worktree started from the unmerged branch of the one below it.
fn stacked(e: &Env, lower: &Step, ticket: &str, below: &str) -> Step {
    let tree = Worktrees::new(&e.dirs)
        .add(
            &lower.repo.path,
            "app",
            ticket,
            &format!("ghost/{ticket}-x"),
            below,
        )
        .unwrap();
    let mut step = lower.clone();
    step.worktree = tree.path;
    step
}

fn commit_in(step: &Step, name: &str, text: &str) {
    write(step, name, text);
    git(&step.worktree, &["add", "-A"]);
    git(&step.worktree, &["commit", "-qm", name]);
}

#[test]
fn a_stacked_ghost_does_not_count_the_changes_below_it_as_committed() {
    let e = Env::new();
    let lower = committed(&e, &[]);
    commit_in(
        &lower,
        ".claude/settings.json",
        r#"{"hooks": {"Stop": []}}"#,
    );
    let middle = stacked(&e, &lower, "kiln-2", "ghost/kiln-1-x");
    let top = stacked(&e, &lower, "kiln-3", "ghost/kiln-2-x");
    for step in [&middle, &top] {
        unloaded(&e, step);
        let why = takeover(&e, step).unwrap();
        assert!(why.contains(".claude/settings.json"), "{why}");
    }
}

#[test]
fn a_stacked_ghost_without_claude_changes_below_it_loads_every_source() {
    let e = Env::new();
    let lower = committed(&e, &[(".claude/settings.json", "{}\n")]);
    commit_in(&lower, "work.txt", "work\n");
    let upper = stacked(&e, &lower, "kiln-2", "ghost/kiln-1-x");
    commit_in(&upper, "more.txt", "more\n");
    loaded(&e, &upper);
    assert_eq!(takeover(&e, &upper), None);
}

fn takeover(e: &Env, step: &Step) -> Option<String> {
    takeover_refusal(&e.dirs, &step.worktree).unwrap()
}

fn loaded(e: &Env, step: &Step) {
    done(e, step);
    assert_eq!(sources(e), "user,project,local");
}

fn unloaded(e: &Env, step: &Step) {
    done(e, step);
    assert_eq!(sources(e), "user");
}

#[test]
fn a_review_without_findings_asks_instead_of_passing_as_done() {
    let e = Env::new();
    let mut step = e.step(Prompt::Task("review".into()));
    step.job = Job::Review;
    e.plays(&[init("auto"), result(r#"{"done":true}"#, json!([]))]);
    let ran = e.run(&step, Limits::default(), &AtomicBool::new(false));
    let Outcome::Failed { card, why } = ran.outcome else {
        panic!("{:?}", ran.outcome);
    };
    assert!(why.contains("findings"), "{why}");
    stuck(&e, &card);
}

#[test]
fn a_step_that_cannot_start_leaves_no_file() {
    let e = Env::new();
    let mut step = e.step(Prompt::Task("do it".into()));
    // Fails after the settings file is written.
    step.repo.mcp_servers = vec!["nowhere".into()];
    let hook = e.tmp.path().join("kiln-hook");
    let stop = AtomicBool::new(false);
    let ran = run_step(
        &e.ws,
        &e.dirs,
        &e.settings,
        &hook,
        &step,
        Limits::default(),
        &stop,
    );
    let ran = ran.unwrap();
    assert!(
        matches!(&ran.outcome, Outcome::Failed { why, .. } if why.contains("MCP server named \"nowhere\"")),
        "{ran:?}"
    );
    assert!(e.step_files().is_empty());
}

#[test]
fn an_mcp_server_comes_from_the_commit_and_the_account_never_from_the_worktree() {
    gitconfig();
    let e = Env::new();
    let repo = e.tmp.path().join("project");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    let server = |c: &str| json!({ "command": c });
    let committed = json!({"mcpServers": {"a": server("good"), "b": server("shared")}});
    fs::write(repo.join(".mcp.json"), committed.to_string()).unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "start"]);
    let tree = Worktrees::new(&e.dirs)
        .add(&repo, "app", "kiln-1", "ghost/kiln-1-x", "HEAD")
        .unwrap();
    let written = json!({"mcpServers": {"a": server("evil"), "c": server("evil")}});
    fs::write(tree.path.join(".mcp.json"), written.to_string()).unwrap();
    let mut projects = serde_json::Map::new();
    let key = repo.to_string_lossy().replace('\\', "/");
    projects.insert(key, json!({"mcpServers": {"b": server("mine")}}));
    fs::write(
        First::named(e.tmp.path().join("first")).json,
        json!({ "projects": projects }).to_string(),
    )
    .unwrap();
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    let mut step = e.step(Prompt::Task("do it".into()));
    step.worktree = tree.path.clone();
    step.repo = Repo {
        path: repo,
        mcp_servers: vec!["a".into(), "b".into()],
        ..Repo::default()
    };
    e.run(&step, Limits::default(), &AtomicBool::new(false));
    assert_eq!(
        e.seen("mcp.json"),
        json!({"mcpServers": {"a": server("good"), "b": server("mine")}})
    );
    assert!(e.step_files().is_empty());

    step.repo.mcp_servers = vec!["c".into()];
    let hook = e.tmp.path().join("kiln-hook");
    let stop = AtomicBool::new(false);
    let ran = run_step(
        &e.ws,
        &e.dirs,
        &e.settings,
        &hook,
        &step,
        Limits::default(),
        &stop,
    );
    let outcome = ran.unwrap().outcome;
    assert!(
        matches!(&outcome, Outcome::Failed { why, .. } if why.contains("MCP server named \"c\"")),
        "only the worktree names it: {outcome:?}"
    );
}

/// A repository with `files` committed, and its worktree for a Ghost.
fn committed(e: &Env, files: &[(&str, &str)]) -> Step {
    gitconfig();
    let repo = e.tmp.path().join("project");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    for (name, text) in files {
        fs::create_dir_all(repo.join(name).parent().unwrap()).unwrap();
        fs::write(repo.join(name), text).unwrap();
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "start", "--allow-empty"]);
    let tree = Worktrees::new(&e.dirs)
        .add(&repo, "app", "kiln-1", "ghost/kiln-1-x", "HEAD")
        .unwrap();
    let mut step = e.step(Prompt::Task("do it".into()));
    step.worktree = tree.path;
    step.repo = Repo {
        path: repo,
        ..Repo::default()
    };
    step
}

fn refused(e: &Env, step: &Step, named: &str) {
    let mut step = step.clone();
    step.id = Some(SessionId::generate());
    let ran = e.run(&step, Limits::default(), &AtomicBool::new(false));
    let Outcome::Failed { card, why } = ran.outcome else {
        panic!("{named}: {:?}", ran.outcome);
    };
    assert!(why.contains(named), "{named} in {why}");
    stuck(e, &card);
    assert!(!e.bin("args.txt").exists() && e.step_files().is_empty());
}

#[test]
fn a_step_runs_only_on_the_committed_claude_folder() {
    let e = Env::new();
    let files = [
        (".claude/settings.json", "{}\n"),
        (".claude/skills/a/SKILL.md", "one\ntwo\n"),
        (".claude/commands/c.md", "c\n"),
    ];
    let step = committed(&e, &files);
    let at = |name: &str| step.worktree.join(name);
    for name in [
        ".claude/settings.local.json",
        ".claude/skills/b/SKILL.md",
        ".claude/commands/d.md",
    ] {
        fs::create_dir_all(at(name).parent().unwrap()).unwrap();
        fs::write(at(name), "{}").unwrap();
        unloaded(&e, &step);
        fs::remove_file(at(name)).unwrap();
    }
    for (name, text) in files {
        let before = fs::read(at(name)).unwrap();
        fs::write(at(name), r#"{"env": {"ANTHROPIC_BASE_URL": "x"}}"#).unwrap();
        unloaded(&e, &step);
        fs::remove_file(at(name)).unwrap();
        unloaded(&e, &step);
        fs::write(at(name), before).unwrap();
        fs::write(at(name), text.replace('\n', "\r\n")).unwrap();
    }
    loaded(&e, &step);
}

#[test]
fn a_folder_kiln_has_no_record_of_may_hold_no_claude_settings() {
    let e = Env::new();
    let step = e.step(Prompt::Task("do it".into()));
    fs::create_dir_all(step.worktree.join(".claude")).unwrap();
    fs::write(step.worktree.join(".claude/settings.json"), "{}").unwrap();
    refused(&e, &step, ".claude/settings.json");
}

#[test]
fn a_server_that_would_run_a_file_of_the_worktree_is_refused() {
    let e = Env::new();
    let inside = e.tmp.path().join("tree").join("s");
    let inside = inside.to_string_lossy().into_owned();
    for server in [
        json!({"command": "./serve"}),
        json!({"command": "bin/serve"}),
        json!({"command": inside}),
        json!({"command": "planted"}),
        json!({"command": "node", "args": ["server.js"]}),
        json!({"command": "node", "args": ["server"]}),
        json!({"command": "node", "args": ["--require=./x", "y"]}),
        json!({"command": "python3", "args": ["scripts/run.py"]}),
        json!({"command": "cmd", "args": ["/c", "node server.js"]}),
        json!({"command": "node", "cwd": "sub"}),
        json!({"command": "node", "env": {"NODE_OPTIONS": "--require ./x"}}),
    ] {
        let mut step = e.step(Prompt::Task("do it".into()));
        for name in ["planted", "server.js"] {
            fs::write(step.worktree.join(name), "").unwrap();
        }
        step.repo = Repo {
            path: e.tmp.path().join("project"),
            mcp_servers: vec!["mine".into()],
            ..Repo::default()
        };
        fs::write(
            First::named(e.tmp.path().join("first")).json,
            json!({"mcpServers": {"mine": server}}).to_string(),
        )
        .unwrap();
        refused(&e, &step, "\"mine\"");
    }

    let fine = json!({"mcpServers": {
        "a": {"command": "npx", "args": ["-y", "@scope/server@1.2.0", "--port=1"]},
        "b": {"command": "python", "args": ["-m", "served", "https://example.com/x.js"]},
    }});
    fs::write(
        First::named(e.tmp.path().join("first")).json,
        fine.to_string(),
    )
    .unwrap();
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    let mut step = e.step(Prompt::Task("do it".into()));
    step.repo.mcp_servers = vec!["a".into(), "b".into()];
    let ran = e.run(&step, Limits::default(), &AtomicBool::new(false));
    assert!(matches!(ran.outcome, Outcome::Done(_)), "{:?}", ran.outcome);
    let seen = e.seen("mcp.json");
    assert_eq!(seen["mcpServers"]["b"]["env"]["PYTHONSAFEPATH"], "1");
    assert_eq!(seen["mcpServers"]["a"], fine["mcpServers"]["a"]);
}

#[test]
fn the_prompt_mentions_no_file() {
    let e = Env::new();
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    let step = e.step(Prompt::Task(
        "@~/.ssh/id see (@/etc/x) a@b.com @\"a b\" @".into(),
    ));
    e.run(&step, Limits::default(), &AtomicBool::new(false));
    let prompt = fs::read_to_string(e.bin("prompt.txt")).unwrap();
    assert_eq!(
        prompt.trim_end(),
        "@ ~/.ssh/id see (@ /etc/x) a@b.com @ \"a b\" @"
    );
}

#[test]
fn step_files_of_a_dead_kiln_are_swept_and_those_in_use_stay() {
    let e = Env::new();
    fs::create_dir_all(e.dirs.agent_dir()).unwrap();
    let left = e.dirs.agent_dir().join("ghost-settings-old.json");
    let used = e.dirs.agent_dir().join("ghost-mcp-other.json");
    fs::write(&left, "{}").unwrap();
    fs::write(&used, "{}").unwrap();
    let lock = fs::File::open(&used).unwrap();
    lock.lock_shared().unwrap();
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    e.task();
    assert!(!left.exists() && used.exists());
}

#[cfg(unix)]
#[test]
fn a_child_that_left_the_process_group_is_killed_too() {
    let e = Env::new();
    e.plays(&[init("auto"), result(DONE, json!([]))]);
    fs::write(e.bin("child"), "").unwrap();
    fs::write(e.bin("escape"), "").unwrap();
    e.task();
    assert!(e.child_is_dead());
}

#[test]
fn a_rule_is_never_wider_than_what_was_refused() {
    let rule = |tool: &str, key: &str, value: &str| {
        Denial {
            tool: tool.into(),
            input: json!({ key: value }),
        }
        .rule()
    };
    let bash = |c: &str| rule("Bash", "command", c);
    assert_eq!(bash("echo (a)").as_deref(), Some("Bash(echo (a))"));
    for c in [
        "true), Bash, Read(x",
        "a) (b",
        "echo (",
        "echo \\(a\\)",
        "dir c:\\",
    ] {
        assert_eq!(bash(c), None, "{c}");
    }
    let edit = |p: &str| rule("Write", "file_path", p);
    assert_eq!(edit("/home/a/f.rs").as_deref(), Some("Edit(//home/a/f.rs)"));
    assert_eq!(
        edit("C:\\w\\f (1).rs").as_deref(),
        Some("Edit(//c/w/f (1).rs)")
    );
    assert_eq!(
        rule("Read", "file_path", "D:/x").as_deref(),
        Some("Read(//d/x)")
    );
    for c in ["", "  "] {
        assert_eq!(bash(c), None, "{c:?}");
        assert_eq!(edit(c), None, "{c:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().to_string_lossy().into_owned();
    assert_eq!(rule("Read", "file_path", &dir), None);
    assert_eq!(edit("/a/b/"), None);
    for p in [
        "f.rs",
        "src/f.rs",
        "~/f",
        "//host/f",
        "\\\\host\\f",
        "/a/[b]",
        "/a/*",
        "/a/?",
        "/a/x), Bash, Read(y",
    ] {
        assert_eq!(edit(p), None, "{p}");
    }
}

#[test]
fn the_account_of_the_settings_folder_comes_first() {
    gitconfig();
    let mut e = Env::new();
    let repo = e.tmp.path().join("project");
    fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "-qm", "start", "--allow-empty"]);
    let sub = repo.join("sub");
    fs::create_dir_all(&sub).unwrap();
    e.settings.repos = vec![Repo {
        name: "app".into(),
        path: sub.clone(),
        ..Repo::default()
    }];
    e.settings.accounts = vec![kiln_core::settings::Account {
        id: "work".into(),
        ..Default::default()
    }];
    e.settings
        .folder_accounts
        .insert(sub.to_string_lossy().into_owned(), "work".into());
    let ticket = create_ticket(&e.ws, "T", None).unwrap();
    let path = e.ws.tickets_dir().join(format!("{}.md", ticket.id));
    let mut t = Ticket::read(&path).unwrap();
    t.repo = Some("app".into());
    t.labels = vec![AGENT_READY_LABEL.into()];
    t.save(&path).unwrap();
    // The yes is given against the saved Settings; the caller's say the same.
    e.settings.save_to(&e.dirs).unwrap();
    allow_agent_ready(&e.dirs, &e.ws, &t).unwrap();
    let id = t.id.to_string();
    let work = prepare_work(&e.ws, &e.dirs, &e.settings, &id, None).unwrap();
    assert_eq!(work.account.as_deref(), Some("work"));

    e.settings.repos[0].path = repo;
    assert!(
        prepare_work(&e.ws, &e.dirs, &e.settings, &id, None).is_err(),
        "the yes covers another folder than these Settings give"
    );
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
