#![allow(clippy::unwrap_used)]

use std::fs;

use serde_json::{Value, json};
use time::OffsetDateTime;

use super::*;
use crate::drift::resolve_card;
use crate::events::{KilnEvent, append_line, kiln_line};
use crate::session::Binding;

struct Env {
    _dir: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    index: Index,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        let ws = Workspace::init(&root, "kiln").unwrap();
        let dirs = Dirs::new(dir.path().join("cfg"), dir.path().join("app"));
        let index = Index::open(&ws, &dirs).unwrap();
        Self {
            _dir: dir,
            ws,
            dirs,
            index,
        }
    }

    /// Logs an ended Session that ran `commands`, syncs, and returns the Script cards raised.
    fn session(&mut self, commands: &[&str]) -> Vec<Card> {
        self.logged(commands, false)
    }

    fn logged(&mut self, commands: &[&str], ghost: bool) -> Vec<Card> {
        let id = SessionId::generate();
        let log = self.dirs.events_dir().join(format!("{id}.jsonl"));
        fs::create_dir_all(self.dirs.events_dir()).unwrap();
        let now = OffsetDateTime::now_utc();
        let started = KilnEvent::SessionStarted {
            binding: Binding::Scratch,
            workspace: workspace_key_of(&self.ws),
            cwd: self.ws.root().to_string_lossy().into_owned(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        };
        append_line(&log, &kiln_line(id.as_str(), now, &started)).unwrap();
        if ghost {
            let mark = kiln_line(id.as_str(), now, &KilnEvent::SessionGhost);
            append_line(&log, &mark).unwrap();
        }
        for c in commands {
            let line = json!({"v": 1, "ts": format_ts(now), "session": id.as_str(), "payload": {
                "hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_input": {"command": c}}});
            append_line(&log, &format!("{line}\n")).unwrap();
        }
        let ended = KilnEvent::SessionEnded {
            reason: "exit".into(),
        };
        append_line(&log, &kiln_line(id.as_str(), now, &ended)).unwrap();
        let (_, cards) = self
            .index
            .sync_sessions_and_cards(&self.dirs, &[], &Default::default())
            .unwrap();
        cards.into_iter().filter(is_script).collect()
    }

    fn scripts(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = fs::read_dir(self.ws.root().join("scripts"))
            .unwrap()
            .flatten()
            .map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                (name, fs::read_to_string(e.path()).unwrap())
            })
            .collect();
        out.sort();
        out
    }
}

const BUILD: &str = "cargo nextest run --workspace --no-fail-fast";

#[test]
fn a_ghost_session_raises_no_script_card() {
    let mut env = Env::new();
    let long = format!(
        "cargo build --workspace &&\r\n  printf '```\\n{}'\n```\n# last line",
        "x".repeat(1500)
    );
    let cards = env.logged(&[&long], true);
    assert_eq!(cards.len(), 0, "{cards:?}");
    let cards = env.session(&[&long]);
    assert_eq!(cards.len(), 1, "{cards:?}");
}

/// At `let long = format!`: Multi-line, long, and with a fence inside: nothing is cut and nothing
/// escapes the block.
///
/// At `let cards = env.session(&[&long]);`: Long enough to be offered after one run.
#[test]
fn approval_saves_exactly_what_was_shown() {
    let mut env = Env::new();
    let long = format!(
        "cargo build --workspace &&\r\n  printf '```\\n{}'\n```\n# last line",
        "x".repeat(1500)
    );
    let cards = env.session(&[&long]);
    assert_eq!(cards.len(), 1, "{cards:?}");
    let card = &cards[0];
    let stored = fs::read_to_string(env.dirs.cards_file()).unwrap();
    assert!(
        !stored.contains("printf"),
        "the card copies no command text"
    );

    let shown = steps_of(&env.dirs, card).unwrap();
    assert_eq!(shown[0].text, long.replace("\r\n", "\n"));
    assert!(env.scripts().is_empty(), "nothing is saved before approval");

    resolve_card(&env.ws, &env.dirs, &card.id, SAVE).unwrap();
    let files = env.scripts();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].0, "cargo-build.md");
    assert!(
        files[0]
            .1
            .contains(&format!("\n````bash\n{}\n````\n", shown[0].text)),
        "{}",
        files[0].1
    );
    assert!(
        files[0]
            .1
            .contains(&format!("machine: \"{}\"", machine_tag()))
    );
    let skill = fs::read_to_string(super::super::skill::skill_path(&env.ws)).unwrap();
    assert!(skill.contains("- cargo-build: "), "{skill}");
    assert!(!skill.contains("printf"));
    let primer = crate::primer::primer_for(&env.ws, &env.dirs, &Binding::Scratch).unwrap();
    assert!(primer.contains("cargo-build") && primer.contains("kiln-scripts"));
    assert!(!primer.contains("printf"));
    assert!(
        env.session(&[&long]).is_empty(),
        "a saved one is not asked again"
    );
}

#[test]
fn a_changed_command_is_not_saved() {
    let mut env = Env::new();
    env.session(&[BUILD]);
    let card = env.session(&[BUILD]).remove(0);
    steps_of(&env.dirs, &card).unwrap();
    let session = card.session.clone().unwrap();
    let log = env.dirs.events_dir().join(format!("{session}.jsonl"));
    let text = fs::read_to_string(&log).unwrap();
    fs::write(&log, text.replace("--no-fail-fast", "--no-fail-fest")).unwrap();
    assert!(steps_of(&env.dirs, &card).is_err());
    assert!(resolve_card(&env.ws, &env.dirs, &card.id, SAVE).is_err());
    assert!(env.scripts().is_empty());
    let cards = CardStore::new(env.dirs.cards_file()).load().unwrap();
    assert!(cards.find(&card.id).unwrap().is_open());
}

/// At `assert!(env.session(&[BUILD]).is_empty());`: Nor as one of its parts.
#[test]
fn a_dismissed_candidate_does_not_come_back() {
    let mut env = Env::new();
    let second = "cargo clippy --workspace --all-targets";
    env.session(&[BUILD, second]);
    let card = env.session(&[BUILD, second]).remove(0);
    resolve_card(&env.ws, &env.dirs, &card.id, DISMISS).unwrap();
    assert!(env.session(&[BUILD, second]).is_empty());
    assert!(env.session(&[BUILD]).is_empty());
    assert!(env.session(&[second]).is_empty());
    assert!(env.scripts().is_empty());
}

#[test]
fn existing_files_are_never_overwritten() {
    let mut env = Env::new();
    let mine = env.ws.root().join("scripts/cargo-nextest.md");
    fs::write(&mine, "my own\n").unwrap();
    env.session(&[BUILD]);
    let card = env.session(&[BUILD]).remove(0);
    resolve_card(&env.ws, &env.dirs, &card.id, SAVE).unwrap();
    assert_eq!(fs::read_to_string(&mine).unwrap(), "my own\n");
    let names: Vec<String> = env.scripts().into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["cargo-nextest-2.md", "cargo-nextest.md"]);
}

#[test]
fn secret_hidden_and_oversized_commands_get_no_card() {
    for command in [
        "curl -H 'Authorization: abc' https://example.test/api/things",
        "cargo run --release -- one \u{1b}[2K two three",
        "cargo run --release -- one \u{202e} two three",
        "cargo run --release -- one\rtwo three four",
        &format!("cargo run --release -- {}", "y ".repeat(MAX_BYTES)),
    ] {
        let mut env = Env::new();
        env.session(&[command]);
        assert!(env.session(&[command]).is_empty(), "{:.60}", command);
    }
}

/// Scripts that agents proposed have their own limit and leave the candidates' alone.
#[test]
fn proposed_script_cards_do_not_count_against_candidates() {
    let mut env = Env::new();
    let store = CardStore::new(env.dirs.cards_file());
    for _ in 0..MAX_OPEN {
        let mut card = Card::new(CardKind::Decision, "p", workspace_key_of(&env.ws));
        card.meta = json!({"type": META_TYPE, "kind": PROPOSED});
        store.append_created(&card).unwrap();
    }
    env.session(&[BUILD]);
    assert_eq!(env.session(&[BUILD]).len(), 1);
}

/// At `let mut env = Env::new();`: A tampered card cannot name a path.
#[test]
fn names_cannot_leave_the_scripts_folder() {
    let step = |t: &str| Step {
        tool: "Bash".into(),
        text: t.into(),
    };
    let name = |t: &str| script_name(CandidateKind::Repeated, &[step(t)]);
    assert_eq!(name("cd /w && /usr/bin/Cargo.exe test -q"), "cargo-test");
    assert_eq!(name("..\\..\\evil ../../etc/passwd"), "evil");
    assert_eq!(name(".. --x"), "script");
    assert_eq!(name("con now"), "con-now");
    assert_eq!(name("nul"), "nul-script");
    assert_eq!(name("skill"), "skill-script");
    let read = Step {
        tool: "Read".into(),
        text: "/a/b/Primer.rs".into(),
    };
    assert_eq!(
        script_name(CandidateKind::Lookup, &[read]),
        "find-primer-rs"
    );
    let mut env = Env::new();
    env.session(&[BUILD]);
    let mut card = env.session(&[BUILD]).remove(0);
    card.meta["key"] = Value::String("../x".into());
    assert!(save(&env.ws, &env.dirs, &card).is_err());
    card.meta["session"] = Value::String("../x".into());
    assert!(steps_of(&env.dirs, &card).is_err());
}
