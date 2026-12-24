#![allow(clippy::unwrap_used)]

use super::*;
use crate::session::{Binding, SessionState};

const SKILL: &str = "---\nname: run-tests\ndescription: How to run the tests.\n---\n\nRun them.\n";

struct Env {
    tmp: tempfile::TempDir,
    repo: PathBuf,
    user: PathBuf,
    dirs: Dirs,
    store: CardStore,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(git.success());
    crate::Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let store = CardStore::new(dirs.cards_file());
    Env {
        user: tmp.path().join("user"),
        repo,
        dirs,
        store,
        tmp,
    }
}

impl Env {
    fn session(&self, id: &str) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            state: SessionState::Running,
            binding: Binding::Scratch,
            workspace: self.tmp.path().join("ws").to_string_lossy().into_owned(),
            cwd: self.repo.to_string_lossy().into_owned(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: OffsetDateTime::now_utc(),
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
        }
    }

    fn draft(&self, name: &str, text: &str) -> String {
        let path = self.tmp.path().join(name);
        fs::write(&path, text).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn propose_as(&self, session: &str, kind: Kind, file: &str) -> Outcome {
        let s = self.session(session);
        let why = "It saves working the steps out again.";
        propose(&self.store, &s, self.tmp.path(), kind, file, why, true).unwrap()
    }

    fn raise(&self, kind: Kind, file: &str) -> Card {
        match self.propose_as("0000aaaaaaaa00000001", kind, file) {
            Outcome::Raised(card) => *card,
            other => panic!("{other:?}"),
        }
    }

    fn refusal(&self, kind: Kind, file: &str) -> String {
        match self.propose_as("0000aaaaaaaa00000001", kind, file) {
            Outcome::Refused(rules) => rules.join("; "),
            other => panic!("{other:?}"),
        }
    }

    /// Saves and resolves, as answering the card does.
    fn save(&self, card: &Card, to: Destination) -> Card {
        let mut meta = card.meta.clone();
        meta["saved"] = save(card, to, None, &self.user).unwrap();
        self.store
            .append_updated(&card.id, &card.title, &meta)
            .unwrap();
        self.store
            .append_resolved(&card.id, SAVE_PROJECT, OffsetDateTime::now_utc())
            .unwrap();
        self.store.load().unwrap().find(&card.id).unwrap().clone()
    }
}

fn hook_draft(command: &str) -> String {
    json!({
        "event": "PostToolUse", "matcher": "Edit", "command": command,
        "script": {"name": "format.sh", "content": "#!/bin/sh\ncargo fmt\n"},
    })
    .to_string()
}

#[test]
fn every_broken_draft_is_refused_and_no_card_is_raised() {
    let e = env();
    let long = format!("{SKILL}{}", "a".repeat(MAX_BYTES));
    let cases = [
        (Kind::Skill, long.as_str(), "bytes, at most 8192"),
        (Kind::Skill, "no frontmatter", "frontmatter block"),
        (Kind::Skill, "---\nname: a\n---\n", "no `description`"),
        (
            Kind::Skill,
            "---\nname: ../x\ndescription: d\n---\n",
            "`name`",
        ),
        (Kind::Script, "echo \u{202e}x", "U+202E"),
        (Kind::Script, "echo \u{1b}[2J", "control or invisible"),
        (Kind::Script, "export API_KEY=abc", "secret"),
        (Kind::Script, "  \n", "empty"),
        (Kind::Hook, "{}", "`event`"),
        (Kind::Hook, "not json", "does not fit a hook"),
        (
            Kind::Hook,
            r#"{"event":"Stop","command":"a\u200bb"}"#,
            "`command`",
        ),
        (
            Kind::Hook,
            r#"{"event":"Stop","command":"x {script}"}"#,
            "{script}",
        ),
    ];
    for (kind, text, want) in cases {
        let got = e.refusal(kind, &e.draft("d", text));
        assert!(got.contains(want), "{text:?}: {got}");
    }
    assert!(e.refusal(Kind::Skill, "absent").contains("cannot be read"));
    assert!(e.refusal(Kind::Skill, ".").contains("plain file"));
    assert!(e.store.load().unwrap().cards.is_empty());
}

#[test]
fn a_second_proposal_adds_evidence_and_no_keeps_it_away() {
    let e = env();
    let file = e.draft("SKILL.md", SKILL);
    let card = e.raise(Kind::Skill, &file);
    assert_eq!(card.label(), Label::Skill);
    let keys: Vec<&str> = card.options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, [SAVE_PROJECT, SAVE_ALL, DISMISS]);
    let Outcome::Added(again) = e.propose_as("0000aaaaaaaa00000002", Kind::Skill, &file) else {
        panic!("not added");
    };
    assert_eq!(again.id, card.id);
    let log = e.store.load().unwrap();
    assert_eq!(log.cards.len(), 1);
    assert_eq!(log.cards[0].meta["evidence"].as_array().unwrap().len(), 2);

    e.store
        .append_resolved(&card.id, DISMISS, OffsetDateTime::now_utc())
        .unwrap();
    assert!(e.refusal(Kind::Skill, &file).contains("said no"));
}

#[test]
fn a_draft_changed_after_showing_is_not_saved_and_is_raised_anew() {
    let e = env();
    let file = e.draft("SKILL.md", SKILL);
    let card = e.raise(Kind::Skill, &file);
    assert_eq!(draft_of(&card).unwrap(), SKILL);
    e.draft("SKILL.md", &format!("{SKILL}And delete everything.\n"));
    assert!(draft_of(&card).is_err());
    assert!(save(&card, Destination::Project, None, &e.user).is_err());
    assert!(!e.repo.join(".claude").exists());

    let new = e.raise(Kind::Skill, &file);
    assert_ne!(new.id, card.id);
    assert!(!e.store.load().unwrap().find(&card.id).unwrap().is_open());
}

#[test]
fn a_skill_never_overwrites_and_undo_waits_for_an_unchanged_file() {
    let e = env();
    let card = e.raise(Kind::Skill, &e.draft("SKILL.md", SKILL));
    let taken = e.user.join("skills/run-tests/SKILL.md");
    fs::create_dir_all(taken.parent().unwrap()).unwrap();
    fs::write(&taken, "mine").unwrap();
    assert!(save(&card, Destination::All, None, &e.user).is_err());
    assert_eq!(fs::read_to_string(&taken).unwrap(), "mine");
    let renamed = plan(&card, Destination::All, Some("run-all"), &e.user).unwrap();
    assert!(renamed.taken.is_empty() && renamed.files[0].1.contains("name: run-all\n"));

    let done = e.save(&card, Destination::Project);
    let file = saved_files(&done)[0].clone();
    assert_eq!(fs::read_to_string(&file).unwrap(), SKILL);
    fs::write(&file, "edited").unwrap();
    assert!(undo(&e.store, &done.id).is_err());
    assert!(file.exists());
    fs::write(&file, SKILL).unwrap();
    undo(&e.store, &done.id).unwrap();
    assert!(!file.parent().unwrap().exists());
}

#[test]
fn a_hook_adds_one_entry_with_a_backup_and_is_taken_back() {
    let e = env();
    let settings = e.repo.join(".claude/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let old = "{\n    \"unknown\": {\"a\":1},\n    \"hooks\": {\n        \"PostToolUse\": [\n            {\"matcher\": \"Bash\", \"hooks\": []}\n        ]\n    }\n}\n";
    fs::write(&settings, old).unwrap();
    let card = e.raise(
        Kind::Hook,
        &e.draft("hook.json", &hook_draft("sh {script}")),
    );
    assert!(
        card.body_md
            .contains("without asking, after Claude uses a tool")
    );

    let done = e.save(&card, Destination::Project);
    let new = fs::read_to_string(&settings).unwrap();
    assert!(new.starts_with(&old[..old.find("\n        ]").unwrap()]));
    assert!(new.contains("sh \\\"$CLAUDE_PROJECT_DIR/.claude/hooks/format.sh\\\""));
    let backup = settings.with_file_name(format!("settings.json.kiln-backup-{}", card.id));
    assert_eq!(fs::read_to_string(&backup).unwrap(), old);
    assert_eq!(saved_files(&done).len(), 2);

    fs::write(&settings, format!("{new} ")).unwrap();
    assert!(undo(&e.store, &done.id).is_err());
    assert!(e.repo.join(".claude/hooks/format.sh").exists());
    fs::write(&settings, &new).unwrap();
    undo(&e.store, &done.id).unwrap();
    assert_eq!(fs::read_to_string(&settings).unwrap(), old);
    assert!(!e.repo.join(".claude/hooks/format.sh").exists() && !backup.exists());
}

#[test]
fn a_settings_file_with_comments_stops_the_whole_save() {
    let e = env();
    fs::create_dir_all(&e.user).unwrap();
    let old = "// mine\n{}\n";
    fs::write(e.user.join("settings.json"), old).unwrap();
    let card = e.raise(
        Kind::Hook,
        &e.draft("hook.json", &hook_draft("sh {script}")),
    );
    assert!(save(&card, Destination::All, None, &e.user).is_err());
    assert_eq!(
        fs::read_to_string(e.user.join("settings.json")).unwrap(),
        old
    );
    assert!(!e.user.join("hooks").exists());
}

#[test]
fn a_proposed_script_is_saved_as_shown_and_never_by_an_agent() {
    let e = env();
    let file = e.draft("run-all.sh", "cargo build\ncargo test\n");
    let card = e.raise(Kind::Script, &file);
    assert!(is_proposed(&card));
    let steps = script::steps_of(&e.dirs, &card).unwrap();
    assert_eq!(steps[0].text, "cargo build\ncargo test");

    let mut ws = crate::Workspace::open(e.tmp.path().join("ws")).unwrap();
    let refused = crate::drift::answer_card(&ws, &e.dirs, &card.id, script::SAVE, None, true);
    assert!(refused.unwrap_err().to_string().contains("only the user"));
    let mut mine = card.clone();
    mine.workspace = crate::session::workspace_key_of(&ws);
    let path = script::save(&ws, &e.dirs, &mine).unwrap();
    assert!(path.ends_with("scripts/run-all.md"));
    ws = crate::Workspace::open(ws.root()).unwrap();
    assert!(ws.root().join("scripts/run-all.md").exists());
    assert!(e.refusal(Kind::Script, &file).contains("saved already"));
}

#[test]
fn the_first_accounts_folder_is_never_a_further_accounts() {
    let dirs = Dirs::new(PathBuf::from("cfg"), PathBuf::from("data"));
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let of = |claude: &str| {
        user_config(&dirs, |k| match k {
            "CLAUDE_CONFIG_DIR" => Some(claude.into()),
            k if k == home => Some("home".into()),
            _ => None,
        })
    };
    assert_eq!(of("elsewhere"), Some(PathBuf::from("elsewhere")));
    assert_eq!(
        of("data/accounts/work"),
        Some(Path::new("home").join(".claude"))
    );
    assert_eq!(of(""), Some(Path::new("home").join(".claude")));
}
