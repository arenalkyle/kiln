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
             if not defined CLAUDE_CONFIG_DIR exit /b 1\r\n\
             if exist \"%~dp0fail-logout\" exit /b 1\r\n\
             echo logout>> \"%~dp0calls\"\r\n\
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
             logout) [ -n \"$CLAUDE_CONFIG_DIR\" ] || exit 1\n\
             [ -f \"$(dirname \"$0\")/fail-logout\" ] && exit 1\n\
             echo logout >> \"$(dirname \"$0\")/calls\"\n\
             rm \"$CLAUDE_CONFIG_DIR/signed-in\" ;;\n\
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

fn profile(display: Option<&str>, full: Option<&str>, email: Option<&str>) -> Profile {
    Profile {
        display_name: display.map(str::to_owned),
        full_name: full.map(str::to_owned),
        email: email.map(str::to_owned),
    }
}

fn with_work(name: &str) -> Settings {
    Settings {
        accounts: vec![Account {
            id: "work".into(),
            name: name.into(),
            ..Account::default()
        }],
        ..Settings::default()
    }
}

fn names(settings: &Settings, status: Option<&str>, work: &Profile) -> Vec<String> {
    account_names(settings, &|id| id.and(status).map(str::to_owned), &|id| {
        id.map(|_| work.clone()).unwrap_or_default()
    })
    .into_iter()
    .map(|a| a.name)
    .collect()
}

#[test]
fn each_step_of_the_name_order_is_used_in_turn() {
    let settings = with_work("");
    for (known, want) in [
        (profile(Some("Dee"), Some("Dee Day"), Some("d@x")), "Dee"),
        (profile(None, Some("Dee Day"), Some("d@x")), "Dee Day"),
        (profile(None, None, Some("d@x")), "d@x"),
        (Profile::default(), "Account 2"),
    ] {
        assert_eq!(names(&settings, None, &known), ["Main account", want]);
    }
}

#[test]
fn a_blank_or_email_nickname_counts_as_missing() {
    let known = profile(Some("Ada"), None, Some("a@x.com"));
    for nickname in ["A@X.com", "   "] {
        assert_eq!(
            names(&with_work(nickname), None, &known)[1],
            "Ada",
            "{nickname:?}"
        );
    }
}

#[test]
fn a_stale_claude_json_is_ignored() {
    let known = profile(Some("Old"), None, Some("old@x"));
    assert_eq!(names(&with_work(""), Some("new@x"), &known)[1], "new@x");
    assert_eq!(names(&with_work(""), None, &known)[1], "Old");
}

#[test]
fn two_equal_names_show_their_emails() {
    let shown: Vec<String> = account_names(&with_work(""), &|_| None, &|id| {
        let email = if id.is_none() { "a@x" } else { "b@x" };
        profile(Some("Ada"), None, Some(email))
    })
    .into_iter()
    .map(|a| a.name)
    .collect();
    assert_eq!(shown, ["a@x", "b@x"]);
}

#[test]
fn a_missing_broken_or_blank_profile_reads_as_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join(".claude.json");
    assert_eq!(read_profile(&file), Profile::default());
    fs::write(&file, "{").unwrap();
    assert_eq!(read_profile(&file), Profile::default());
    fs::write(
        &file,
        r#"{"oauthAccount":{"displayName":" ","emailAddress":"a@x"}}"#,
    )
    .unwrap();
    assert_eq!(read_profile(&file), profile(None, None, Some("a@x")));
}

#[test]
fn signing_the_first_account_out_leaves_its_files() {
    let tmp = tempfile::tempdir().unwrap();
    let claude = fake_claude(tmp.path(), false);
    let claude = claude.to_str().unwrap();
    let first = First::named(tmp.path().join("first"));
    fs::create_dir_all(&first.dir).unwrap();
    fs::write(first.dir.join("CLAUDE.md"), "mine").unwrap();
    fs::write(first.dir.join("signed-in"), "in").unwrap();
    sign_out_first(claude, &first).unwrap();
    assert!(tmp.path().join("calls").exists(), "the sign-out ran");
    assert_eq!(
        fs::read_to_string(first.dir.join("CLAUDE.md")).unwrap(),
        "mine"
    );
}

#[test]
fn a_failed_sign_out_of_the_first_account_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let claude = fake_claude(tmp.path(), false);
    fs::write(tmp.path().join("fail-logout"), "").unwrap();
    let first = First::named(tmp.path().join("first"));
    fs::create_dir_all(&first.dir).unwrap();
    let error = sign_out_first(claude.to_str().unwrap(), &first).unwrap_err();
    assert!(error.to_string().contains("claude auth logout"), "{error}");
}

#[test]
fn the_first_accounts_sign_out_names_its_folder_only_as_the_environment_does() {
    let named = First::named("folder".into());
    let dir = |cmd: &Command| {
        cmd.get_envs()
            .find(|(k, _)| *k == ENV_CLAUDE_DIR)
            .map(|(_, v)| v.map(ToOwned::to_owned))
    };
    assert_eq!(
        dir(&logout_first("claude", &named)),
        Some(Some("folder".into()))
    );
    let at_home = First {
        dir: Path::new("home").join(".claude"),
        json: Path::new("home").join(".claude.json"),
    };
    assert_eq!(dir(&logout_first("claude", &at_home)), Some(None));
}

#[test]
fn the_first_added_account_serves_while_the_first_is_removed() {
    let mut settings = with_work("");
    assert_eq!(serving(&settings, None).unwrap(), None);
    assert_eq!(serving(&settings, Some("")).unwrap(), None);
    settings.first_account_removed = true;
    assert_eq!(serving(&settings, None).unwrap().as_deref(), Some("work"));
    assert_eq!(
        serving(&settings, Some("")).unwrap().as_deref(),
        Some("work")
    );
    assert_eq!(serving(&settings, Some("b")).unwrap().as_deref(), Some("b"));
    settings.accounts.clear();
    let error = serving(&settings, None).unwrap_err();
    assert!(error.to_string().contains(NO_ACCOUNT), "{error}");
}

/// A main account that logs in by key would otherwise show as signed out.
#[test]
fn the_first_accounts_status_keeps_a_login_by_key() {
    let cmd = status_of_first("claude", &First::named("folder".into()));
    for name in LOGIN_ENV {
        assert!(!cmd.get_envs().any(|(k, _)| k == name), "{name}");
    }
    assert!(
        cmd.get_envs()
            .any(|(k, v)| k == ENV_CLAUDE_DIR && v.is_some())
    );
}
