#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

/// A `claude` whose `auth` signs in by leaving a file in the config folder.
fn fake_claude(folder: &Path, login_waits: bool) -> PathBuf {
    let (name, script) = if cfg!(windows) {
        let wait = if login_waits {
            "ping -n 30 127.0.0.1 >nul"
        } else {
            "echo in> \"%CLAUDE_CONFIG_DIR%\\signed-in\""
        };
        let script = format!(
            "@echo off\r\n\
             if \"%2\"==\"status\" goto status\r\n\
             if \"%2\"==\"logout\" goto logout\r\n\
             {wait}\r\nexit /b 0\r\n\
             :status\r\n\
             if exist \"%CLAUDE_CONFIG_DIR%\\signed-in\" goto in\r\n\
             echo {{\"loggedIn\":false}}\r\nexit /b 1\r\n\
             :in\r\n\
             echo {{\"loggedIn\":true,\"email\":\"a@example.com\",\"subscriptionType\":\"max\"}}\r\n\
             exit /b 0\r\n\
             :logout\r\n\
             del \"%CLAUDE_CONFIG_DIR%\\signed-in\"\r\n"
        );
        ("claude.cmd", script)
    } else {
        let wait = if login_waits {
            "sleep 30"
        } else {
            "echo in > \"$CLAUDE_CONFIG_DIR/signed-in\""
        };
        let script = format!(
            "#!/bin/sh\ncase \"$2\" in\n\
             status) if [ -f \"$CLAUDE_CONFIG_DIR/signed-in\" ]; then\n\
             echo '{{\"loggedIn\":true,\"email\":\"a@example.com\",\"subscriptionType\":\"max\"}}'\n\
             else echo '{{\"loggedIn\":false}}'; exit 1; fi ;;\n\
             logout) rm \"$CLAUDE_CONFIG_DIR/signed-in\" ;;\n\
             login) {wait} ;;\nesac\n"
        );
        ("claude", script)
    };
    let path = folder.join(name);
    fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn finish(mut running: SignIn) -> bool {
    let begun = Instant::now();
    loop {
        if let Some(ok) = running.poll() {
            return ok;
        }
        assert!(begun.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn signs_in_reads_the_status_and_signs_out() {
    let tmp = tempfile::tempdir().unwrap();
    let claude = fake_claude(tmp.path(), false);
    let claude = claude.to_str().unwrap();
    let dir = tmp.path().join("account");
    assert!(finish(sign_in(claude, Some(&dir)).unwrap()));
    assert_eq!(
        status(claude, Some(&dir)).unwrap(),
        Status {
            logged_in: true,
            email: Some("a@example.com".into()),
            plan: Some("max".into()),
        }
    );
    sign_out(claude, Some(&dir)).unwrap();
    assert!(!status(claude, Some(&dir)).unwrap().logged_in);
}

#[test]
fn a_cancelled_sign_in_stops_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let claude = fake_claude(tmp.path(), true);
    let dir = tmp.path().join("account");
    let mut running = sign_in(claude.to_str().unwrap(), Some(&dir)).unwrap();
    assert_eq!(running.poll(), None);
    let begun = Instant::now();
    running.cancel();
    assert!(begun.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_missing_claude_is_an_error() {
    assert!(status("no-such-claude-program", None).is_err());
}

#[test]
fn the_first_account_is_the_environment_folder_or_the_one_at_home() {
    let named = First::from_env(|k| (k == ENV_CLAUDE_DIR).then(|| "/x".into())).unwrap();
    assert_eq!(named.json, Path::new("/x").join(".claude.json"));
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let plain = First::from_env(|k| (k == home).then(|| "/h".into())).unwrap();
    assert_eq!(plain.dir, Path::new("/h").join(".claude"));
    assert_eq!(plain.json, Path::new("/h").join(".claude.json"));
    assert_eq!(First::from_env(|_| None), None);
}

#[test]
fn only_kilns_own_folder_of_an_account_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
    let first = First::named(tmp.path().join("first"));
    fs::create_dir_all(&first.dir).unwrap();
    let account = |id: &str, dir: Option<PathBuf>| Account {
        id: id.into(),
        dir,
        ..Account::default()
    };
    let own = dirs.data_dir().join("accounts").join("a");
    assert_eq!(folder(&dirs, &account("a", None)).unwrap(), own);
    fs::create_dir_all(own.join("projects")).unwrap();
    assert!(remove_folder(&dirs, &account("a", None), &first).unwrap());
    assert!(!own.exists());
    let chosen = tmp.path().join("chosen");
    fs::create_dir_all(&chosen).unwrap();
    assert!(!remove_folder(&dirs, &account("a", Some(chosen.clone())), &first).unwrap());
    assert!(chosen.exists());
    fs::create_dir_all(&own).unwrap();
    let inside = First::named(own.join("first"));
    fs::create_dir_all(&inside.dir).unwrap();
    assert!(remove_folder(&dirs, &account("a", None), &inside).is_err());
    for id in ["", "..", "a/b"] {
        assert!(folder(&dirs, &account(id, None)).is_err(), "{id}");
    }
}

#[test]
fn a_further_account_does_not_inherit_a_login_from_the_environment() {
    let further = auth("claude", &["status"], Some(Path::new("further")));
    for name in LOGIN_ENV {
        assert!(
            further.get_envs().any(|(k, v)| k == name && v.is_none()),
            "{name}"
        );
    }
    let first = auth("claude", &["status"], None);
    assert_eq!(first.get_envs().count(), 0);
}
