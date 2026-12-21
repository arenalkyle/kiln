//! `kiln diff`, `kiln git prune` and `kiln worktree` against real temp repositories.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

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

fn env() -> Env {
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

/// Starts a Session in `cwd`, lets `work` change files, and ends it.
fn session(e: &Env, binding: Binding, cwd: &Path, work: impl FnOnce()) -> String {
    let settings = Settings {
        agent_command: "agent-x".into(),
        ..Settings::default()
    };
    let p = prepare_session_opts(
        &e.ws,
        &e.dirs,
        &settings,
        Path::new("kiln-hook"),
        binding,
        cwd,
        &StartOptions::default(),
    )
    .unwrap();
    work();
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
fn diff_stat_patch_and_ticket() {
    let e = env();
    let id = session(&e, Binding::Ticket("kiln-1".into()), &e.repo, || {
        fs::write(e.repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        fs::write(e.repo.join("new.txt"), "n\n").unwrap();
    });
    // The CLI takes the end snapshot of the ended Session itself.
    let v = json(&kiln(&e, &["diff", &id, "--json"]));
    assert_eq!(v["status"], "ok");
    assert_eq!(v["session"], id);
    let files = v["diff"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["path"], "a.txt");
    assert_eq!(files[0]["status"], "M");
    assert_eq!(files[0]["added"], 1);
    assert_eq!(files[1]["status"], "A");
    assert_eq!(v["diff"]["added"], 2);
    assert_eq!(v["diff"]["live"], false);

    let text = kiln(&e, &["diff", &id[..10], "--stat"]);
    assert!(text.status.success());
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("M  a.txt  +1 -0"), "{text}");
    assert!(text.contains("2 file(s) changed"), "{text}");

    let patch = kiln(&e, &["diff", &id, "--patch", "a.txt"]);
    assert!(String::from_utf8_lossy(&patch.stdout).contains("+three"));
    let missing = kiln(&e, &["diff", &id, "--patch", "nope.txt"]);
    assert_eq!(missing.status.code(), Some(1));

    let t = json(&kiln(&e, &["diff", "--ticket", "KILN-1", "--json"]));
    assert_eq!(t["ticket"], "KILN-1");
    assert_eq!(t["repos"].as_array().unwrap().len(), 1);
    assert_eq!(t["repos"][0]["files"].as_array().unwrap().len(), 2);

    assert_eq!(kiln(&e, &["diff", "ffff"]).status.code(), Some(2));
    assert_eq!(kiln(&e, &["diff"]).status.code(), Some(1));

    // Prune: nothing is old enough at 30 days, everything at 0.
    let kept = json(&kiln(&e, &["git", "prune", "--older-than", "30", "--json"]));
    assert_eq!(kept["refs"], 0);
    let gone = json(&kiln(&e, &["git", "prune", "--older-than", "0", "--json"]));
    assert_eq!(
        (gone["sessions"].clone(), gone["refs"].clone()),
        (1.into(), 2.into())
    );
    let after = json(&kiln(&e, &["diff", &id, "--json"]));
    assert_eq!(after["status"], "no_snapshot");
}

#[test]
fn a_session_outside_git_reports_it() {
    let e = env();
    let plain = e.tmp.path().join("plain");
    fs::create_dir_all(&plain).unwrap();
    if kiln_core::git::repo_info(&plain).unwrap().is_some() {
        return;
    }
    let id = session(&e, Binding::Scratch, &plain, || {});
    let v = json(&kiln(&e, &["diff", &id, "--json"]));
    assert_eq!(v["status"], "not_a_repo");
    assert_eq!(v["reason"], "not a git repo");
    assert!(v["diff"].is_null());
    let text = kiln(&e, &["diff", &id]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("not a git repo"));
}

#[test]
fn worktree_list_and_remove() {
    let e = env();
    let made = kiln_core::git::worktree::ensure(&e.repo, "", "kiln-9").unwrap();
    let repo = e.repo.to_str().unwrap();
    let v = json(&kiln(&e, &["worktree", "list", "--repo", repo, "--json"]));
    let list = v["worktrees"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["ticket"], "kiln-9");
    assert_eq!(list[0]["dirty"], false);

    fs::write(made.worktree.path.join("wip.txt"), "x\n").unwrap();
    let refused = kiln(&e, &["worktree", "remove", "kiln-9", "--repo", repo]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("uncommitted"));
    assert!(made.worktree.path.is_dir());
    let forced = kiln(
        &e,
        &["worktree", "remove", "kiln-9", "--force", "--repo", repo],
    );
    assert!(forced.status.success());
    assert!(!made.worktree.path.exists());
    let v = json(&kiln(&e, &["worktree", "list", "--repo", repo, "--json"]));
    assert!(v["worktrees"].as_array().unwrap().is_empty());
}

/// A hook line as `kiln-hook` writes it.
fn hook_line(id: &str, secs: u32, payload: &serde_json::Value) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "v": 1,
            "ts": format!("2026-12-21T10:00:{secs:02}.000Z"),
            "session": id,
            "payload": payload,
        })
    )
}

#[test]
fn activity_lists_and_groups_what_a_session_did() {
    let e = env();
    let abs = |name: &str| e.repo.join(name).to_string_lossy().into_owned();
    let id = session(&e, Binding::Ticket("kiln-3".into()), &e.repo, || {
        fs::write(e.repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        fs::write(e.repo.join("new.txt"), "n\n").unwrap();
    });
    let log = e.dirs.events_dir().join(format!("{id}.jsonl"));
    let call = |tool: &str, input: serde_json::Value| {
        serde_json::json!({
            "hook_event_name": "PostToolUse", "tool_name": tool,
            "tool_input": input, "tool_response": {},
        })
    };
    let calls = [
        call("Read", serde_json::json!({"file_path": abs("a.txt")})),
        call("Edit", serde_json::json!({"file_path": abs("a.txt")})),
        call("Write", serde_json::json!({"file_path": abs("new.txt")})),
        call("Grep", serde_json::json!({"pattern": "two"})),
        call("Bash", serde_json::json!({"command": "ls"})),
    ];
    for (n, c) in calls.iter().enumerate() {
        let secs = 10 + u32::try_from(n).unwrap();
        append_line(&log, &hook_line(&id, secs, c)).unwrap();
    }

    let v = json(&kiln(&e, &["activity", &id, "--json"]));
    assert_eq!(v["session"], id);
    let got: Vec<(String, String)> = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            let what = x["path"].as_str().or(x["detail"].as_str()).unwrap();
            (x["kind"].as_str().unwrap().to_owned(), what.to_owned())
        })
        .collect();
    let want = [
        ("read", "a.txt"),
        ("edited", "a.txt"),
        ("created", "new.txt"),
        ("searched", "two"),
        ("command", "ls"),
    ];
    assert_eq!(
        got,
        want.map(|(k, w)| (k.to_owned(), w.to_owned())).to_vec()
    );

    let g = json(&kiln(&e, &["activity", &id[..10], "--by-file", "--json"]));
    let files = g["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    let a = files.iter().find(|f| f["path"] == "a.txt").unwrap();
    assert_eq!(
        (a["reads"].clone(), a["edits"].clone()),
        (1.into(), 1.into())
    );

    let text = kiln(&e, &["activity", &id]);
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("created  new.txt"), "{text}");
    assert_eq!(kiln(&e, &["activity", "ffff"]).status.code(), Some(2));
}
