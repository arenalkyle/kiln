//! The diff sidebar's ranges (17.2) on temp repositories. `gh` is always a stand-in script.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kiln_core::git::overview::{PatchLoad, load_range_patch};
use kiln_core::layout::DiffTarget;
use kiln_core::repos::{
    ChangedFile, Selection, base_ref, branch_commits, default_branch, ends, files, patch, pr_base,
    review_diff,
};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn commit(dir: &Path, file: &str, text: &str) -> String {
    fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", &format!("add {file}")]);
    git(dir, &["rev-parse", "HEAD"])
}

/// `main` with `base.txt`, then branch `work` with `one.txt` and `two.txt`.
fn branched(dir: &Path) -> (String, String) {
    git(dir, &["init", "-q"]);
    git(dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    commit(dir, "base.txt", "base\n");
    git(dir, &["checkout", "-q", "-b", "work"]);
    let one = commit(dir, "one.txt", "1\n");
    let two = commit(dir, "two.txt", "2\n");
    (one, two)
}

fn listed(files: &[ChangedFile]) -> Vec<(char, &str, bool, Option<u64>)> {
    files
        .iter()
        .map(|f| {
            let c = &f.change;
            (c.status, c.path.as_str(), f.untracked, c.added)
        })
        .collect()
}

/// At `assert_eq!(base_ref(root, Some("gone")).unwrap(), …`: A base this repository does not have
/// falls back to the default branch.
///
/// At `let first = git(root, &["rev-list", …`: The first commit of the repository has no parent.
#[test]
fn the_commit_list_and_ranges_follow_the_base() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (one, two) = branched(root);
    fs::write(root.join("two.txt"), "2\nmore\n").unwrap();
    fs::write(root.join("new.txt"), "a\nb").unwrap();

    assert_eq!(default_branch(root).unwrap(), "refs/heads/main");
    assert_eq!(base_ref(root, Some("gone")).unwrap(), "refs/heads/main");
    assert_eq!(base_ref(root, Some("work")).unwrap(), "refs/heads/work");
    let base = base_ref(root, None).unwrap();
    let commits = branch_commits(root, &base).unwrap();
    let got: Vec<_> = commits
        .iter()
        .map(|c| (c.id.as_str(), c.subject.as_str()))
        .collect();
    assert_eq!(got, [(&*two, "add two.txt"), (&*one, "add one.txt")]);
    assert!(commits.iter().all(|c| (c.added, c.removed) == (1, 0)));

    let show = |sel: &Selection| {
        let e = ends(root, Some(&base), sel).unwrap();
        (files(root, &e).unwrap(), e)
    };
    let (uncommitted, _) = show(&Selection::Uncommitted);
    assert_eq!(
        listed(&uncommitted),
        [
            ('A', "new.txt", true, Some(2)),
            ('M', "two.txt", false, Some(1))
        ]
    );
    let (all, _) = show(&Selection::All);
    assert_eq!(
        listed(&all),
        [
            ('A', "new.txt", true, Some(2)),
            ('A', "one.txt", false, Some(1)),
            ('A', "two.txt", false, Some(2))
        ]
    );
    let single = |id: &str| Selection::Commits {
        newest: id.to_owned(),
        oldest: id.to_owned(),
    };
    let (only_one, _) = show(&single(&one));
    assert_eq!(listed(&only_one), [('A', "one.txt", false, Some(1))]);
    let (both, _) = show(&Selection::Commits {
        newest: two.clone(),
        oldest: one.clone(),
    });
    assert_eq!(both.len(), 2);
    let first = git(root, &["rev-list", "--max-parents=0", "HEAD"]);
    let (initial, _) = show(&single(&first));
    assert_eq!(listed(&initial), [('A', "base.txt", false, Some(1))]);
    let gone = Selection::Commits {
        newest: "0".repeat(40),
        oldest: one,
    };
    assert!(ends(root, Some(&base), &gone).is_err());
}

#[test]
fn patches_cover_tracked_and_untracked_files_and_open_as_tabs() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    branched(root);
    fs::write(root.join("two.txt"), "two\n").unwrap();
    fs::write(root.join("new.txt"), "a\nb").unwrap();
    fs::write(root.join("bin"), [0u8, 1, 2]).unwrap();
    let e = ends(root, None, &Selection::Uncommitted).unwrap();
    let list = files(root, &e).unwrap();
    let of = |name: &str| {
        let file = list.iter().find(|f| f.change.path == name).unwrap();
        kiln_core::git::patch::parse(&patch(root, &e, file, 3).unwrap())
    };
    assert_eq!(of("two.txt").counts(), (1, 1));
    assert_eq!(of("new.txt").counts(), (2, 0));
    assert!(of("bin").binary);

    let target = DiffTarget::range(
        root.to_string_lossy(),
        "new.txt",
        e.from.clone(),
        e.to.clone(),
    );
    match load_range_patch(&target).unwrap().unwrap() {
        PatchLoad::Patch { patch, live, .. } => assert!(live && patch.counts() == (2, 0)),
        other => panic!("{other:?}"),
    }
    assert!(
        load_range_patch(&DiffTarget::session("s", "a"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_review_diff_snapshots_the_working_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    branched(root);
    fs::write(root.join("new.txt"), "fresh\n").unwrap();
    let before = git(root, &["status", "--porcelain"]);
    let e = ends(root, Some("refs/heads/main"), &Selection::All).unwrap();
    let diff = review_diff(root, &e).unwrap();
    let paths: Vec<_> = diff.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["new.txt", "one.txt", "two.txt"]);
    assert!(diff.live);
    assert!(diff.patch("new.txt").unwrap().unwrap().contains("+fresh"));
    assert_eq!(git(root, &["status", "--porcelain"]), before);
}

#[test]
fn a_repo_without_commits_lists_everything_as_new() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("a"), "x\n").unwrap();
    git(root, &["add", "a"]);
    fs::write(root.join("b"), "y\n").unwrap();
    let e = ends(root, None, &Selection::Uncommitted).unwrap();
    let list = files(root, &e).unwrap();
    assert_eq!(
        listed(&list),
        [('A', "a", false, Some(1)), ('A', "b", true, Some(1))]
    );
    assert!(patch(root, &e, &list[0], 3).unwrap().contains("+x"));
    assert!(branch_commits(root, "refs/heads/main").unwrap().is_empty());
}

/// A stand-in for `gh`, run through the shell so no freshly written file is executed.
fn fake_gh(dir: &Path, answer: &str, code: u8) -> Vec<String> {
    let path: PathBuf = dir.join(if cfg!(windows) { "gh.cmd" } else { "gh.sh" });
    let script = if cfg!(windows) {
        fs::write(dir.join("answer"), answer).unwrap();
        format!("@type \"%~dp0answer\"\r\n@exit /b {code}\r\n")
    } else {
        format!("echo '{answer}'\nexit {code}\n")
    };
    fs::write(&path, script).unwrap();
    let path = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        vec!["cmd".into(), "/c".into(), path]
    } else {
        vec!["sh".into(), path]
    }
}

#[test]
fn the_pull_request_base_is_asked_only_of_a_repo_with_a_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir(&root).unwrap();
    branched(&root);
    let ask = |answer: &str, code: u8| {
        let command = fake_gh(tmp.path(), answer, code);
        let command: Vec<&str> = command.iter().map(String::as_str).collect();
        pr_base(&command, &root)
    };
    let open = r#"{"baseRefName":"dev","state":"OPEN"}"#;
    assert_eq!(ask(open, 0), None, "no remote");
    git(
        &root,
        &["remote", "add", "origin", "https://example.test/x.git"],
    );
    assert_eq!(ask(open, 0), Some("dev".into()));
    assert_eq!(ask(open, 1), None, "gh failed");
    assert_eq!(pr_base(&["kiln-no-such-gh"], &root), None);
}
