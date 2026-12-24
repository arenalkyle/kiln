//! Reading a running shell's folder and grouping changes by repository, with real shells and git.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use kiln_core::repos::{RepoTracker, uncommitted};
use kiln_core::terminal::{SpawnSpec, TerminalHandle, TerminalId, TerminalService};

fn git(dir: &Path, args: &[&str]) {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap()
}

fn on_path(exe: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(exe).is_file()))
}

/// Starts `program` in a folder, changes folder by typing `cd`, and waits for Kiln to see it.
///
/// At `let cd: &[u8] = if program.starts_with("cmd")`: cmd does not understand single quotes.
///
/// At `if kiln_core::folders::is_powershell(program)`: Wait for PowerShell's first prompt report,
/// then for the terminal to go quiet. pwsh sends the folder report from its prompt function, before
/// PSReadLine takes over the tty. Keys typed then are echoed in cooked mode and Enter is lost, so
/// type only once output stops.
fn follows_cd(program: &str, args: &[&str]) -> TerminalHandle {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("moved here");
    std::fs::create_dir(&target).unwrap();
    let service = TerminalService::new();
    let id = service
        .spawn(SpawnSpec {
            program: Some(program.into()),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            cwd: Some(tmp.path().to_path_buf()),
            ..SpawnSpec::default()
        })
        .unwrap();
    let term = service.get(id).unwrap();
    let cd: &[u8] = if program.starts_with("cmd") {
        b"cd moved here\r"
    } else {
        b"cd 'moved here'\r"
    };
    if kiln_core::folders::is_powershell(program) {
        let start = Instant::now();
        while term.reported_cwd().is_none() && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let start = Instant::now();
        let mut seen = term.generation();
        let mut since = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            let now = term.generation();
            if now != seen {
                (seen, since) = (now, Instant::now());
            } else if since.elapsed() >= Duration::from_secs(1) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    term.write(cd);
    let want = canonical(&target);
    let start = Instant::now();
    let mut seen = None;
    while start.elapsed() < Duration::from_secs(30) {
        seen = term
            .current_folder()
            .and_then(|p| std::fs::canonicalize(p).ok());
        if seen.as_ref() == Some(&want) {
            return term;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let screen: Vec<String> = term.with_model(|m| (0..24).map(|i| m.line_text(i)).collect());
    panic!(
        "{program}: current folder is {seen:?}, want {want:?}; reported {:?}; screen: {screen:#?}",
        term.reported_cwd()
    );
}

#[cfg(windows)]
#[test]
fn cmd_folder_is_read_from_its_process() {
    follows_cd("cmd.exe", &[]);
}

#[cfg(windows)]
#[test]
fn windows_powershell_reports_its_folder() {
    let term = follows_cd("powershell.exe", &["-NoLogo", "-NoProfile"]);
    assert!(term.reported_cwd().is_some());
}

#[test]
fn pwsh_reports_its_folder() {
    let exe = if cfg!(windows) { "pwsh.exe" } else { "pwsh" };
    if !on_path(exe) {
        eprintln!("skipped: {exe} is not installed");
        return;
    }
    follows_cd(exe, &["-NoLogo", "-NoProfile"]);
}

#[cfg(unix)]
#[test]
fn sh_folder_is_read_from_its_process() {
    follows_cd("/bin/sh", &[]);
}

#[cfg(unix)]
#[test]
fn zsh_folder_is_read_from_its_process() {
    if !Path::new("/bin/zsh").exists() {
        eprintln!("skipped: zsh is not installed");
        return;
    }
    follows_cd("/bin/zsh", &["-f"]);
}

#[test]
fn uncommitted_files_of_a_repo_with_and_without_commits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(root.join("gone.txt"), "x\n").unwrap();
    let paths = |files: &[kiln_core::repos::ChangedFile]| {
        files
            .iter()
            .map(|f| {
                let c = &f.change;
                (c.path.clone(), c.status, c.added, c.removed, f.untracked)
            })
            .collect::<Vec<_>>()
    };
    git(root, &["add", "a.txt"]);
    assert_eq!(
        paths(&uncommitted(root).unwrap()),
        vec![
            ("a.txt".into(), 'A', Some(2), Some(0), false),
            ("gone.txt".into(), 'A', Some(1), Some(0), true),
        ]
    );
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "c"]);
    assert!(uncommitted(root).unwrap().is_empty());

    std::fs::write(root.join("a.txt"), "one\nthree\n").unwrap();
    std::fs::remove_file(root.join("gone.txt")).unwrap();
    std::fs::create_dir(root.join("new")).unwrap();
    std::fs::write(root.join("new/b.txt"), "no newline").unwrap();
    std::fs::write(root.join("new/bin"), [0u8, 1]).unwrap();
    std::fs::write(root.join(".gitignore"), "ignored\n").unwrap();
    std::fs::write(root.join("ignored"), "i\n").unwrap();
    git(&root.join("new"), &["init", "-q", "nested"]);
    std::fs::write(root.join("new/nested/n.txt"), "n\n").unwrap();
    assert_eq!(
        paths(&uncommitted(root).unwrap()),
        vec![
            (".gitignore".into(), 'A', Some(1), Some(0), true),
            ("a.txt".into(), 'M', Some(1), Some(1), false),
            ("gone.txt".into(), 'D', Some(0), Some(1), false),
            ("new/b.txt".into(), 'A', Some(1), Some(0), true),
            ("new/bin".into(), 'A', None, None, true),
        ]
    );
}

#[test]
fn repos_are_tracked_per_session_and_marked_shared() {
    let tmp = tempfile::tempdir().unwrap();
    let (one, two, plain) = (
        tmp.path().join("one"),
        tmp.path().join("two"),
        tmp.path().join("plain"),
    );
    for dir in [&one, &two, &plain] {
        std::fs::create_dir_all(dir.join("sub")).unwrap();
    }
    git(&one, &["init", "-q"]);
    git(&two, &["init", "-q"]);
    std::fs::write(one.join("sub/f"), "f\n").unwrap();

    let (a, b) = (TerminalId(1), TerminalId(2));
    let mut tracker = RepoTracker::default();
    tracker.observe(a, &[one.join("sub"), one.clone(), plain.clone()]);
    tracker.observe(b, std::slice::from_ref(&two));
    assert_eq!(tracker.repos(Some(a)), vec![(canonical_clean(&one), false)]);
    assert_eq!(tracker.repos(None).len(), 2);

    tracker.observe(b, &[one.join("sub")]);
    let groups = tracker.groups(Some(a));
    assert_eq!(groups.len(), 1);
    assert!(groups[0].shared);
    assert_eq!(groups[0].files[0].change.path, "sub/f");

    tracker.close(b);
    assert_eq!(tracker.repos(None), vec![(canonical_clean(&one), true)]);
}

/// The canonical path without Windows' `\\?\` prefix, as the tracker reports it.
fn canonical_clean(p: &Path) -> PathBuf {
    let c = canonical(p);
    let s = c.to_string_lossy();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
}

#[test]
fn a_shells_repo_is_picked_up_from_the_running_terminal() {
    let tmp = tempfile::tempdir().unwrap();
    git(tmp.path(), &["init", "-q"]);
    let service = TerminalService::new();
    let id = service
        .spawn(SpawnSpec {
            cwd: Some(tmp.path().to_path_buf()),
            ..SpawnSpec::default()
        })
        .unwrap();
    let mut tracker = RepoTracker::default();
    let start = Instant::now();
    while tracker.repos(Some(id)).is_empty() {
        assert!(start.elapsed() < Duration::from_secs(30), "no repo seen");
        tracker.refresh(&service);
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(tracker.repos(Some(id))[0].0, canonical_clean(tmp.path()));
    service.close(id);
    tracker.refresh(&service);
    assert!(tracker.repos(None).is_empty());
}

/// `bin\bash.exe` is a launcher: the shell that moves is its child.
#[cfg(windows)]
#[test]
fn git_bash_folder_is_read_from_the_shell_behind_its_launcher() {
    let exe = r"C:\Program Files\Git\bin\bash.exe";
    if !Path::new(exe).exists() {
        eprintln!("skipped: Git Bash is not installed");
        return;
    }
    follows_cd(exe, &["--norc", "-i"]);
}
