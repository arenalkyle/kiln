//! Two Sessions, two Claude accounts, one set of skills and memory, with a fake `claude`.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kiln_core::accounts::{ENV_CLAUDE_DIR, First, LOGIN_ENV};
use kiln_core::index::Index;
use kiln_core::session::{
    Binding, PreparedSession, StartOptions, account_of, prepare_session_opts,
};
use kiln_core::settings::Account;
use kiln_core::{Dirs, Settings, Workspace};

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A `claude` that prints the memory and a skill of the folder it is told to use.
fn fake_claude(folder: &Path) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    if cfg!(windows) {
        let path = folder.join("claude.cmd");
        put(
            &path,
            "@echo off\r\ntype \"%CLAUDE_CONFIG_DIR%\\CLAUDE.md\"\r\n\
             type \"%CLAUDE_CONFIG_DIR%\\skills\\k\\SKILL.md\"\r\n",
        );
        path
    } else {
        let path = folder.join("claude");
        put(
            &path,
            "#!/bin/sh\ncat \"$CLAUDE_CONFIG_DIR/CLAUDE.md\" \"$CLAUDE_CONFIG_DIR/skills/k/SKILL.md\"\n",
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }
}

fn run(session: &PreparedSession, first: &Path) -> (Option<String>, String) {
    let spec = &session.spawn;
    let out = Command::new(spec.program.as_ref().unwrap())
        .args(&spec.args)
        .env(ENV_CLAUDE_DIR, first)
        .envs(spec.env.iter().filter(|(k, _)| k != "PATH").cloned())
        .output()
        .unwrap();
    let dir = spec
        .env
        .iter()
        .find(|(k, _)| k == ENV_CLAUDE_DIR)
        .map(|(_, v)| v.clone());
    (dir, String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn two_sessions_use_two_folders_and_see_the_same_skill_and_memory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = root.join("first");
    put(&first.join("CLAUDE.md"), "shared memory\n");
    put(&first.join("skills/k/SKILL.md"), "shared skill\n");
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let settings = Settings {
        agent_command: format!("\"{}\"", fake_claude(&root.join("bin")).display()),
        playwright_mcp_command: String::new(),
        accounts: vec![Account {
            id: "work".into(),
            ..Account::default()
        }],
        ..Settings::default()
    };
    let start = |account: Option<&str>| {
        prepare_session_opts(
            &ws,
            &dirs,
            &settings,
            Path::new("kiln-hook"),
            Binding::Scratch,
            root,
            &StartOptions {
                snapshot: false,
                account: account.map(str::to_owned),
                first_account: Some(First::named(first.clone())),
                ..StartOptions::default()
            },
        )
    };
    let one = start(None).unwrap();
    let two = start(Some("work")).unwrap();
    assert!(two.notices.is_empty(), "{:?}", two.notices);
    let (own_dir, own) = run(&one, &first);
    let (other_dir, other) = run(&two, &first);
    assert_eq!(own_dir, None);
    let folder = dirs.data_dir().join("accounts").join("work");
    assert_eq!(
        other_dir.as_deref(),
        Some(folder.to_string_lossy().as_ref())
    );
    for text in [own, other] {
        assert!(text.contains("shared memory"), "{text}");
        assert!(text.contains("shared skill"), "{text}");
    }
    assert_eq!(account_of(&dirs, &one.id), None);
    assert_eq!(account_of(&dirs, &two.id).as_deref(), Some("work"));
    assert!(start(Some("nobody")).is_err());
    assert!(one.spawn.env_remove.is_empty());
    assert_eq!(two.spawn.env_remove, LOGIN_ENV);

    let mut index = Index::open(&ws, &dirs).unwrap();
    index.sync_sessions(&dirs, &[]).unwrap();
    let account = |id: &str| index.session(id).unwrap().account;
    assert_eq!(account(one.id.as_str()), None);
    assert_eq!(account(two.id.as_str()).as_deref(), Some("work"));
    drop(index);

    // A version 5 index is upgraded in place and its Sessions still load.
    let file = fs::read_dir(dirs.data_dir().join("index"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "sqlite"))
        .unwrap();
    rusqlite::Connection::open(file)
        .unwrap()
        .execute_batch(
            "ALTER TABLE sessions DROP COLUMN account;
             UPDATE meta SET value = '5' WHERE key = 'schema_version';",
        )
        .unwrap();
    let index = Index::open(&ws, &dirs).unwrap();
    assert_eq!(index.sessions().unwrap().len(), 2);
    assert_eq!(index.session(two.id.as_str()).unwrap().account, None);
}

#[test]
fn without_the_first_account_new_sessions_take_the_added_one() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let first = root.join("first");
    fs::create_dir_all(&first).unwrap();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let mut settings = Settings {
        agent_command: format!("\"{}\"", fake_claude(&root.join("bin")).display()),
        playwright_mcp_command: String::new(),
        first_account_removed: true,
        accounts: vec![Account {
            id: "work".into(),
            ..Account::default()
        }],
        ..Settings::default()
    };
    let start = |settings: &Settings, resume: Option<&str>, ghost: bool| {
        prepare_session_opts(
            &ws,
            &dirs,
            settings,
            Path::new("kiln-hook"),
            Binding::Scratch,
            root,
            &StartOptions {
                snapshot: false,
                resume: resume.map(str::to_owned),
                ghost,
                first_account: Some(First::named(first.clone())),
                ..StartOptions::default()
            },
        )
    };
    for ghost in [false, true] {
        let session = start(&settings, None, ghost).unwrap();
        assert_eq!(account_of(&dirs, &session.id).as_deref(), Some("work"));
    }
    // Its conversation is in the first account's folder, so it resumes there.
    let conversation = "0b0e2c52-6f1c-4c38-9a53-1d2b6a0f7a11";
    let resumed = start(&settings, Some(conversation), false).unwrap();
    assert_eq!(account_of(&dirs, &resumed.id), None);
    assert!(resumed.spawn.env.iter().all(|(k, _)| k != ENV_CLAUDE_DIR));

    settings.accounts.clear();
    for resume in [None, Some(conversation)] {
        let error = start(&settings, resume, false).err().unwrap();
        assert!(
            error.to_string().contains("Add an account first"),
            "{error}"
        );
    }

    settings.first_account_removed = false;
    let session = start(&settings, None, false).unwrap();
    assert_eq!(account_of(&dirs, &session.id), None);
}
