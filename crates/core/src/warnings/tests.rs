#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use super::*;
use crate::digest::{Digest, DigestCache};
use crate::shellcmd;

fn found(command: &str, shell: Shell, dir: &str) -> Vec<Destructive> {
    let parts = shellcmd::parts(command, shell);
    (0..parts.len())
        .filter_map(|i| destructive(&parts, i, dir, shell))
        .map(|f| f.kind)
        .collect()
}

#[test]
fn destructive_commands_match() {
    use Destructive::{Database, Files, Git};
    let dir = resolve(env!("CARGO_MANIFEST_DIR"), "");
    let posix = [
        ("git reset --hard", Git),
        ("git reset --hard origin/main", Git),
        ("git -C sub -c a=b reset --hard", Git),
        ("git checkout -- src/a.rs", Git),
        ("git checkout .", Git),
        ("git checkout -f main", Git),
        ("git checkout main src/a.rs", Git),
        ("git checkout Cargo.toml", Git),
        ("git switch -f main", Git),
        ("git switch --discard-changes main", Git),
        ("git restore src/a.rs", Git),
        ("git restore --staged --worktree a", Git),
        ("git clean -fd", Git),
        ("git stash", Git),
        ("git stash pop", Git),
        ("git push --force", Git),
        ("git push --force-with-lease origin x", Git),
        ("git push -f", Git),
        ("git push origin --delete old", Git),
        ("git push --mirror", Git),
        ("git push origin +main", Git),
        ("git branch -D old", Git),
        ("git branch -d old", Git),
        ("git worktree remove --force ../wt", Git),
        ("sudo rtk git reset --hard", Git),
        ("cargo build && git reset --hard", Git),
        ("bash -c 'git reset --hard'", Git),
        ("rm -rf src", Files),
        ("rm -r -f .", Files),
        ("rm --recursive src", Files),
        ("rm -rf target src", Files),
        ("rm -rf target/../src", Files),
        ("find . -name '*.rs' -delete", Files),
        ("cmd /c rd /s /q src", Files),
        ("cmd /c rd /s/q src", Files),
        ("cmd /c rmdir /s/q src", Files),
        ("rm -rf ~", Files),
        ("rm -rf $HOME", Files),
        ("rm -rf \"${HOME}/src\"", Files),
        ("ls | xargs rm -rf", Files),
        ("find . -print0 | xargs -0 -I {} rm -rf {}", Files),
        ("find . -name '*.rs' -exec rm {} \\;", Files),
        ("sudo -u x rm -rf src", Files),
        ("git push origin :br", Git),
        ("bash <<EOF\nrm -rf src\nEOF", Files),
        ("true || { rm -rf src; }", Files),
        ("f() { git reset --hard; }", Git),
        ("psql -c 'DROP TABLE users'", Database),
        ("psql app <<SQL\ndrop schema public cascade;\nSQL", Database),
        ("mysql -e 'truncate table t'", Database),
        ("sqlite3 a.db 'DROP DATABASE x'", Database),
        ("sqlcmd -Q 'TRUNCATE TABLE t'", Database),
    ];
    for (command, kind) in posix {
        assert_eq!(found(command, Shell::Posix, &dir), [kind], "{command}");
    }
    let powershell = [
        ("Remove-Item -Recurse -Force src", Files),
        ("remove-item src -r", Files),
        ("ri -Rec .\\src", Files),
        ("rm -Force -Recurse src", Files),
        ("Get-ChildItem | Remove-Item -Recurse", Files),
        ("del /s *.rs", Files),
        ("git reset --hard", Git),
        ("if (Test-Path x) { Remove-Item -Recurse -Force x }", Files),
        ("try {git reset --hard} catch {}", Git),
        ("Remove-Item x -Recurse:$true", Files),
        ("gci src -r | Remove-Item -Recurse", Files),
        ("powershell -Command \"git clean -xf\"", Git),
    ];
    for (command, kind) in powershell {
        assert_eq!(found(command, Shell::PowerShell, &dir), [kind], "{command}");
    }
}

#[test]
fn harmless_commands_do_not_match() {
    let posix = [
        "git reset",
        "git reset --soft HEAD~1",
        "git checkout main",
        "git checkout -b new origin/main",
        "git switch -c new",
        "git restore --staged a",
        "git clean -n",
        "git clean -fdn",
        "git clean --dry-run -f",
        "git stash list",
        "git stash show -p",
        "git push",
        "git push -u origin x",
        "git push --force --dry-run",
        "git branch -a",
        "git worktree remove ../wt",
        "git commit -m 'git reset --hard'",
        "git commit -m \"$(cat <<'EOF'\nrm -rf src\nEOF\n)\"",
        "echo git reset --hard",
        "grep -r 'rm -rf' .",
        "rm a.txt",
        "rm -f a.txt",
        "rm -rf target",
        "rm -rf ./node_modules crates/x/target/debug dist build .next a/__pycache__",
        "rm -rf /tmp/x",
        "rm -rf \"$TMPDIR/x\"",
        "find target -delete",
        "find . -name a",
        "psql -c 'select 1'",
        "psql -c 'select truncate(1.5, 0)'",
        "echo 'DROP TABLE users'",
        "cat > a.sql <<EOF\nDROP TABLE users;\nEOF",
        "rm -rf ~/p/target",
        "rm -rf ${OUT}/dist",
        "find target -exec rm {} +",
        "echo {a,b} ${HOME}",
    ];
    for command in posix {
        assert_eq!(found(command, Shell::Posix, "/work/repo"), [], "{command}");
    }
    let temp = std::env::temp_dir()
        .join("scratch")
        .to_string_lossy()
        .into_owned();
    let powershell = [
        "Remove-Item a.txt -Force",
        "Remove-Item -Recurse -Force target",
        "Remove-Item -Recurse src -WhatIf",
        "Remove-Item -Recurse $env:TEMP\\x -ErrorAction SilentlyContinue",
        &format!("Remove-Item -Recurse '{temp}'"),
        "Write-Output 'git reset --hard'",
        "gci target -r | Remove-Item -Recurse",
        "Remove-Item x -Recurse:$false",
        "Remove-Item -Recurse ${env:TEMP}\\x",
    ];
    for command in powershell {
        assert_eq!(
            found(command, Shell::PowerShell, "/work/repo"),
            [],
            "{command}"
        );
    }
}

#[test]
fn folders_above_the_repository_are_not_build_folders() {
    let dir = "/work/build/repo";
    assert_eq!(found("rm -rf src", Shell::Posix, dir), [Destructive::Files]);
    assert_eq!(found("rm -rf .", Shell::Posix, dir), [Destructive::Files]);
    assert_eq!(found("rm -rf target", Shell::Posix, dir), []);
}

/// Session logs in a folder, read through a [`DigestCache`].
struct Logs {
    dir: tempfile::TempDir,
    cache: DigestCache,
    at: u32,
}

impl Logs {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            cache: DigestCache::default(),
            at: 0,
        }
    }

    fn path(&self, session: &str) -> PathBuf {
        self.dir.path().join(format!("{session}.jsonl"))
    }

    fn send(&mut self, session: &str, cwd: &Path, mut payload: Value) {
        self.at += 1;
        payload["cwd"] = json!(cwd);
        let line = json!({
            "v": 1,
            "ts": format!("2026-12-23T10:{:02}:{:02}Z", self.at / 60, self.at % 60),
            "session": session,
            "payload": payload,
        });
        let path = self.path(session);
        let mut log = fs::read_to_string(&path).unwrap_or_default();
        log.push_str(&format!("{line}\n"));
        fs::write(path, log).unwrap();
    }

    fn call(&mut self, session: &str, cwd: &Path, event: &str, command: &str) {
        self.send(
            session,
            cwd,
            json!({"hook_event_name": event, "tool_name": "Bash", "tool_use_id": command,
                "tool_input": {"command": command}, "tool_response": {"stdout": ""},
                "error": "Exit code 1"}),
        );
    }

    fn event(&mut self, session: &str, cwd: &Path, name: &str) {
        self.send(session, cwd, json!({"hook_event_name": name}));
    }

    fn edit(&mut self, session: &str, file: &Path) {
        let cwd = file.parent().unwrap();
        self.send(
            session,
            cwd,
            json!({"hook_event_name": "PostToolUse", "tool_name": "Edit",
                "tool_input": {"file_path": file}}),
        );
    }

    fn digest(&mut self, session: &str) -> Digest {
        let log = self.path(session);
        let root = self.dir.path().to_string_lossy().into_owned();
        let tracker = self.cache.refreshed(session, &log, &root, &[]);
        tracker.unwrap().digest()
    }

    fn all(&mut self, sessions: &[&str]) -> Vec<Digest> {
        for s in sessions {
            self.digest(s);
        }
        sessions.iter().map(|s| self.digest(s)).collect()
    }
}

fn states(digest: &Digest) -> Vec<(&str, WarningState)> {
    digest
        .warnings
        .iter()
        .map(|w| (w.command.as_str(), w.state))
        .collect()
}

#[test]
fn denied_failed_and_allowed() {
    let mut logs = Logs::new();
    let cwd = PathBuf::from("/work/repo");
    logs.call("a", &cwd, "PreToolUse", "rm -rf one");
    assert_eq!(
        states(&logs.digest("a")),
        [("rm -rf one", WarningState::Asked)]
    );
    let id = logs.digest("a").warnings[0].id.clone();
    logs.call("a", &cwd, "PostToolUse", "rm -rf one");
    logs.call("a", &cwd, "PreToolUse", "rm -rf two");
    logs.call("a", &cwd, "PostToolUseFailure", "rm -rf two");
    logs.call("a", &cwd, "PreToolUse", "rm -rf three");
    logs.event("a", &cwd, "Stop");
    let digest = logs.digest("a");
    assert_eq!(
        states(&digest),
        [
            ("rm -rf two", WarningState::Failed),
            ("rm -rf one", WarningState::Ran),
        ]
    );
    assert_eq!(digest.warnings[1].id, id);
    assert_eq!(digest.warnings[1].text(str::to_owned), "Ran `rm -rf one`");
    logs.cache = DigestCache::default();
    assert_eq!(logs.digest("a").warnings, digest.warnings);
}

fn git_in(dir: &Path, date: &str, args: &[&str]) {
    let none = dir.join("no-such-config");
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", &none)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

const BEFORE: &str = "2026-12-23T09:00:00Z";
const AFTER: &str = "2026-12-23T11:00:00Z";

fn repo(dir: &Path) -> PathBuf {
    let repo = dir.join("repo");
    fs::create_dir(&repo).unwrap();
    git_in(&repo, BEFORE, &["init", "-q"]);
    fs::write(repo.join("a.rs"), "one").unwrap();
    git_in(&repo, BEFORE, &["add", "."]);
    git_in(&repo, BEFORE, &["commit", "-qm", "one"]);
    repo
}

fn same_file(digest: &Digest) -> Vec<&str> {
    let mut others: Vec<&str> = digest
        .warnings
        .iter()
        .filter(|w| w.kind.path() == Some("a.rs"))
        .filter_map(|w| w.kind.other())
        .collect();
    others.sort_unstable();
    others
}

#[test]
fn three_sessions_on_one_file_until_it_is_committed_or_they_end() {
    let mut logs = Logs::new();
    let repo = repo(logs.dir.path());
    for s in ["a", "b", "c"] {
        logs.edit(s, &repo.join("a.rs"));
    }
    let digests = logs.all(&["a", "b", "c"]);
    assert_eq!(same_file(&digests[0]), ["b", "c"]);
    assert_eq!(same_file(&digests[1]), ["a", "c"]);
    assert_eq!(same_file(&digests[2]), ["a", "b"]);
    assert_eq!(digests[0].touched[0].others, ["b", "c"]);
    let text = digests[0].warnings[0].text(|_| "2".to_owned());
    assert_eq!(text, "Session 2 also changed a.rs and has not committed it");

    logs.event("c", &repo, "SessionEnd");
    let digests = logs.all(&["a", "b", "c"]);
    assert_eq!(same_file(&digests[0]), ["b"]);
    assert!(digests[2].warnings.is_empty());

    fs::write(repo.join("a.rs"), "two").unwrap();
    git_in(&repo, AFTER, &["commit", "-qam", "two"]);
    let digests = logs.all(&["a", "b"]);
    assert!(digests[0].warnings.is_empty(), "{:?}", digests[0].warnings);
    assert!(digests[1].warnings.is_empty());
    assert_eq!(digests[0].touched[0].others, ["b"]);
}

#[test]
fn a_destructive_git_command_warns_who_shares_the_checkout_and_no_other_worktree() {
    let mut logs = Logs::new();
    let repo = repo(logs.dir.path());
    let linked = logs.dir.path().join("linked");
    git_in(
        &repo,
        BEFORE,
        &["worktree", "add", "-q", linked.to_str().unwrap(), "-b", "x"],
    );
    logs.event("a", &repo, "UserPromptSubmit");
    logs.event("b", &repo, "UserPromptSubmit");
    logs.event("c", &linked, "UserPromptSubmit");
    logs.call("a", &repo, "PreToolUse", "git reset --hard");
    logs.call("a", &repo, "PostToolUse", "git reset --hard");
    logs.call("a", &repo, "PreToolUse", "git push --force");
    let digests = logs.all(&["a", "b", "c"]);
    let shared = |d: &Digest| -> Vec<String> {
        d.warnings
            .iter()
            .filter(|w| w.kind.as_str() == "same_checkout")
            .map(|w| w.text(str::to_owned))
            .collect()
    };
    assert_eq!(
        shared(&digests[0]),
        ["Ran `git reset --hard` in a checkout Session b works in"]
    );
    assert_eq!(
        shared(&digests[1]),
        ["Session a ran `git reset --hard` in a checkout this Session works in"]
    );
    assert!(digests[2].warnings.is_empty());
}
