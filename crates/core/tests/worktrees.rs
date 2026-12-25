//! Ghost worktrees against real temporary git repositories, with the user's git configuration
//! left out.

#![allow(clippy::unwrap_used)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use kiln_core::Dirs;
use kiln_core::git::worktree::{Worktrees, ghost_branch};

fn gitconfig() -> &'static Path {
    static CFG: OnceLock<PathBuf> = OnceLock::new();
    CFG.get_or_init(|| {
        let cfg = tempfile::tempdir().unwrap().keep().join("gitconfig");
        fs::write(
            &cfg,
            "[user]\n\tname = Test\n\temail = test@example.test\n[init]\n\tdefaultBranch = main\n\
             [commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n\
             [status]\n\tshowUntrackedFiles = no\n",
        )
        .unwrap();
        kiln_core::git::set_extra_env(vec![
            (OsString::from("GIT_CONFIG_GLOBAL"), cfg.clone().into()),
            (OsString::from("GIT_CONFIG_NOSYSTEM"), "1".into()),
        ]);
        cfg
    })
}

fn g(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", gitconfig())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn commit(dir: &Path, file: &str) {
    fs::write(dir.join(file), file).unwrap();
    g(dir, &["add", "-A"]);
    g(dir, &["commit", "-qm", file]);
}

struct Env {
    tmp: tempfile::TempDir,
    repo: PathBuf,
    trees: Worktrees,
}

/// A repository and local app data whose folder names have spaces.
fn env() -> Env {
    gitconfig();
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("my project");
    fs::create_dir_all(&repo).unwrap();
    g(&repo, &["init", "-q"]);
    fs::write(repo.join(".gitignore"), "built/\n").unwrap();
    commit(&repo, "a.txt");
    let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("app data"));
    let trees = Worktrees::new(&dirs);
    Env { tmp, repo, trees }
}

impl Env {
    fn add(&self) -> PathBuf {
        let branch = ghost_branch("kiln-4", "Fix the Thing!");
        self.trees
            .add(&self.repo, "my project", "kiln-4", &branch, "HEAD")
            .unwrap()
            .path
    }

    fn refusal(&self, path: &Path) -> String {
        let why = self.trees.remove(path).unwrap_err().to_string();
        assert!(path.exists(), "nothing is deleted: {why}");
        why
    }
}

#[test]
fn a_branch_name_is_short_and_safe() {
    assert_eq!(
        ghost_branch("kiln-4", "Fix: the  thing?"),
        "ghost/kiln-4-fix-the-thing"
    );
    assert_eq!(ghost_branch("kiln-4", "..."), "ghost/kiln-4");
    assert!(ghost_branch("kiln-4", &"word ".repeat(30)).len() <= 53);
}

#[test]
fn add_list_and_remove_with_spaces_in_the_paths() {
    let e = env();
    let path = e.add();
    assert!(path.join("a.txt").is_file());
    assert_eq!(
        path,
        e.trees.path_for("my project", "kiln-4"),
        "<data>/worktrees/<repo>/<ticket>"
    );
    assert_eq!(
        g(&path, &["branch", "--show-current"]),
        "ghost/kiln-4-fix-the-thing"
    );
    assert_eq!(e.add(), path, "the same one again");
    assert_eq!(e.trees.list().unwrap().len(), 1);
    fs::create_dir(path.join("built")).unwrap();
    fs::write(path.join("built/out"), "x").unwrap();
    e.trees.remove(&path).unwrap();
    assert!(!path.exists());
    assert!(e.trees.list().unwrap().is_empty());
    g(&e.repo, &["rev-parse", "ghost/kiln-4-fix-the-thing"]);
}

#[test]
fn uncommitted_and_unpushed_work_is_never_removed() {
    let e = env();
    let path = e.add();
    fs::write(path.join("new.txt"), "x").unwrap();
    assert!(e.refusal(&path).contains("uncommitted"), "untracked");
    g(&path, &["add", "new.txt"]);
    assert!(e.refusal(&path).contains("uncommitted"), "staged");
    g(&path, &["commit", "-qm", "work"]);
    assert!(e.refusal(&path).contains("not pushed"));
    fs::write(path.join("a.txt"), "changed").unwrap();
    assert!(e.refusal(&path).contains("uncommitted"), "changed");
    g(&path, &["checkout", "-q", "a.txt"]);

    g(&path, &["checkout", "-q", "--detach", "HEAD~1"]);
    assert!(e.refusal(&path).contains("not pushed"), "on the branch");
    g(&path, &["checkout", "-q", "ghost/kiln-4-fix-the-thing"]);

    let remote = e.tmp.path().join("remote.git");
    g(e.tmp.path(), &["init", "-q", "--bare", "remote.git"]);
    g(
        &e.repo,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    g(&path, &["push", "-q", "origin", "HEAD"]);
    e.trees.remove(&path).unwrap();
    assert!(!path.exists());
}

#[test]
fn a_worktree_kiln_did_not_make_is_left_alone() {
    let e = env();
    let theirs = e.tmp.path().join("their tree");
    g(
        &e.repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mine",
            theirs.to_str().unwrap(),
        ],
    );
    assert!(e.refusal(&theirs).contains("Kiln did not make"));
    assert!(e.refusal(&e.repo).contains("Kiln did not make"));

    let path = e.trees.path_for("my project", "kiln-4");
    g(
        &e.repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "also",
            path.to_str().unwrap(),
        ],
    );
    let err = e
        .trees
        .add(&e.repo, "my project", "kiln-4", "ghost/kiln-4", "HEAD")
        .unwrap_err();
    assert!(err.to_string().contains("Kiln did not make"), "{err}");
    assert!(e.refusal(&path).contains("Kiln did not make"));
}

#[test]
fn a_branch_that_exists_is_checked_out_with_its_commits() {
    let e = env();
    g(&e.repo, &["checkout", "-q", "-b", "ghost/kiln-4"]);
    commit(&e.repo, "earlier.txt");
    g(&e.repo, &["checkout", "-q", "main"]);
    let made = e
        .trees
        .add(&e.repo, "my project", "kiln-4", "ghost/kiln-4", "main")
        .unwrap();
    assert!(made.path.join("earlier.txt").is_file());
    assert!(e.refusal(&made.path).contains("not pushed"));
}

#[test]
fn a_deleted_folder_is_forgotten_and_can_be_made_again() {
    let e = env();
    let path = e.add();
    fs::remove_dir_all(&path).unwrap();
    assert_eq!(e.add(), path);
    assert!(path.join("a.txt").is_file());
    fs::remove_dir_all(&path).unwrap();
    e.trees.remove(&path).unwrap();
    assert!(e.trees.list().unwrap().is_empty());
    assert!(!g(&e.repo, &["worktree", "list"]).contains("kiln-4"));
}

#[test]
fn a_worktree_left_by_a_failing_hook_is_on_the_list() {
    let e = env();
    let hook = e.repo.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let add = || {
        e.trees
            .add(&e.repo, "my project", "kiln-4", "ghost/kiln-4", "HEAD")
    };
    add().unwrap_err();
    let listed = e.trees.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].path.join("a.txt").is_file());
    assert_eq!(add().unwrap(), listed[0]);
    e.trees.remove(&listed[0].path).unwrap();
}

#[test]
fn a_git_that_makes_no_folder_leaves_no_list_entry() {
    let e = env();
    e.trees
        .add(&e.repo, "my project", "kiln-4", "main", "HEAD")
        .unwrap_err();
    assert!(e.trees.list().unwrap().is_empty());
}

#[test]
fn a_worktree_whose_add_was_cut_off_is_not_handed_out() {
    let e = env();
    let add = || {
        e.trees
            .add(&e.repo, "my project", "kiln-4", "ghost/kiln-4", "HEAD")
    };
    let made = add().unwrap();
    // What a killed `git worktree add` leaves in the list.
    let file = e.tmp.path().join("app data").join("worktrees.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    doc["worktrees"][0]["unfinished"] = true.into();
    fs::write(&file, doc.to_string()).unwrap();
    let err = add().unwrap_err();
    assert!(err.to_string().contains("not made completely"), "{err}");

    fs::remove_dir_all(&made.path).unwrap();
    assert!(!add().unwrap().unfinished);
    assert!(!e.trees.list().unwrap()[0].unfinished);
}

#[test]
fn a_repository_without_commits_gets_no_worktree() {
    let e = env();
    let empty = e.tmp.path().join("empty");
    fs::create_dir_all(&empty).unwrap();
    g(&empty, &["init", "-q"]);
    let err = e
        .trees
        .add(&empty, "empty", "kiln-4", "ghost/kiln-4", "HEAD")
        .unwrap_err();
    assert!(err.to_string().contains("no commits"), "{err}");
    assert!(e.trees.list().unwrap().is_empty());
}

#[test]
fn a_removed_worktree_is_remembered() {
    // Row 45: a Session that ran in a Ghost worktree still belongs to its repository.
    let e = env();
    let path = e.add();
    e.trees.remove(&path).unwrap();
    let repo = e.trees.removed_repo(&path.join("src")).unwrap();
    assert_eq!(
        repo.map(|r| fs::canonicalize(r).unwrap()),
        Some(fs::canonicalize(&e.repo).unwrap())
    );
}
