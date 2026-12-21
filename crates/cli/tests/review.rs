//! `kiln review` with the fake reviewer (the `kiln` binary itself, `--smoke-reviewer`).
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use kiln_core::cards::CardStore;
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::session::{Binding, StartOptions, prepare_session_opts};
use kiln_core::{Dirs, Settings, Workspace};
use time::OffsetDateTime;

fn gitconfig() -> &'static PathBuf {
    static CFG: OnceLock<PathBuf> = OnceLock::new();
    CFG.get_or_init(|| {
        let cfg = tempfile::tempdir().unwrap().keep().join("gitconfig");
        fs::write(
            &cfg,
            "[user]\n\tname = Test\n\temail = test@example.test\n[init]\n\tdefaultBranch = main\n\
             [commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n",
        )
        .unwrap();
        kiln_core::git::set_extra_env(vec![
            ("GIT_CONFIG_GLOBAL".into(), cfg.clone().into_os_string()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ]);
        cfg
    })
}

fn g(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", gitconfig())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
}

struct Env {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    repo: PathBuf,
}

fn env(reviewer: &str, canned: &str) -> Env {
    gitconfig();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let ws = Workspace::init(root.join("ws"), "kiln").unwrap();
    let dirs = Dirs::new(root.join("config"), root.join("data"));
    let repo = root.join("proj");
    fs::create_dir_all(&repo).unwrap();
    g(&repo, &["init", "-q"]);
    fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
    g(&repo, &["add", "-A"]);
    g(&repo, &["commit", "-q", "-m", "init"]);
    let exe = env!("CARGO_BIN_EXE_kiln");
    fs::create_dir_all(dirs.config_dir()).unwrap();
    fs::write(
        dirs.settings_file(),
        format!(
            "reviewer_cli = \"{reviewer}\"\nreview_timeout_secs = 60\nreviewer_command = '\"{exe}\" --smoke-reviewer {reviewer} canned={canned}'\n"
        ),
    )
    .unwrap();
    Env {
        tmp,
        ws,
        dirs,
        repo,
    }
}

fn kiln(e: &Env, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kiln"))
        .args(args)
        .arg("--workspace")
        .arg(e.ws.root())
        .env("KILN_CONFIG_DIR", e.tmp.path().join("config"))
        .env("KILN_DATA_DIR", e.tmp.path().join("data"))
        .env("GIT_CONFIG_GLOBAL", gitconfig())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
}

fn json(o: &Output) -> serde_json::Value {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

fn session(e: &Env) -> String {
    let p = prepare_session_opts(
        &e.ws,
        &e.dirs,
        &Settings {
            agent_command: "agent-x".into(),
            ..Settings::default()
        },
        Path::new("kiln-hook"),
        Binding::Ticket("kiln-1".into()),
        &e.repo,
        &StartOptions::default(),
    )
    .unwrap();
    fs::write(e.repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let id = p.id.to_string();
    let line = kiln_line(
        &id,
        OffsetDateTime::now_utc(),
        &KilnEvent::TerminalExited { code: Some(0) },
    );
    append_line(&e.dirs.events_dir().join(format!("{id}.jsonl")), &line).unwrap();
    id
}

#[test]
fn review_raises_cards_for_a_session_then_dedupes_for_the_ticket() {
    for reviewer in ["codex", "copilot"] {
        let e = env(reviewer, "two");
        let id = session(&e);
        let v = json(&kiln(&e, &["review", &id, "--json"]));
        assert_eq!(v["status"], "ok", "{v}");
        assert_eq!(v["findings"], 2);
        assert_eq!(v["cards"].as_array().unwrap().len(), 2);
        let log = CardStore::new(e.dirs.cards_file()).load().unwrap();
        assert_eq!(log.open().count(), 2);

        let v = json(&kiln(&e, &["review", "--ticket", "kiln-1", "--json"]));
        assert_eq!(v["status"], "ok", "{v}");
        assert_eq!(v["cards"].as_array().unwrap().len(), 0, "deduped");
        let text = kiln(&e, &["review", &id]);
        assert!(text.status.success());
        assert!(String::from_utf8_lossy(&text.stdout).contains("review "));
    }
}

#[test]
fn invalid_output_and_a_missing_reviewer_are_reported() {
    let e = env("codex", "invalid");
    let id = session(&e);
    let v = json(&kiln(&e, &["review", &id, "--json"]));
    assert_eq!(v["status"], "invalid");
    assert_eq!(v["cards"][0]["title"], "Review produced no valid findings");

    fs::write(e.dirs.settings_file(), "reviewer_cli = \"none\"\n").unwrap();
    let out = kiln(&e, &["review", &id]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no reviewer"));
}
