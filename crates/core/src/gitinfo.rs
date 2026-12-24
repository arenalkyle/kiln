//! Which repository, worktree and branch a working directory is in (header chips). Runs `git`
//! with a time limit; call it off the UI thread.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What `git` says about a directory. All `None` outside a repository.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitInfo {
    /// Folder name of the repository (for a linked worktree, of the main checkout).
    pub repo: Option<String>,
    /// Current branch; `None` on a detached HEAD.
    pub branch: Option<String>,
    /// Folder name of the worktree, only when `cwd` is in a linked (not the main) worktree.
    pub worktree: Option<String>,
}

const LIMIT: Duration = Duration::from_secs(2);

/// At `cmd.creation_flags(0x0800_0000);`: CREATE_NO_WINDOW
fn git_lines(cwd: &Path, args: &[&str]) -> Option<Vec<String>> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().ok()?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    Some(out.lines().map(str::to_owned).collect())
}

fn absolute(cwd: &Path, text: &str) -> PathBuf {
    let p = PathBuf::from(text);
    let p = if p.is_absolute() { p } else { cwd.join(p) };
    std::fs::canonicalize(&p).unwrap_or(p)
}

fn name_of(p: &Path) -> Option<String> {
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Probes `cwd`. Returns the empty [`GitInfo`] when git is missing, `cwd` is not in a
/// repository, or git takes longer than two seconds.
///
/// At `return match lines.as_slice()`: An unborn branch prints no HEAD line; the layout is still
/// known.
pub fn probe(cwd: &Path) -> GitInfo {
    let Some(lines) = git_lines(
        cwd,
        &[
            "rev-parse",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
            "--abbrev-ref",
            "HEAD",
        ],
    ) else {
        return GitInfo::default();
    };
    let [top, git_dir, common, head] = lines.as_slice() else {
        return match lines.as_slice() {
            [top, git_dir, common] => describe(cwd, top, git_dir, common, None),
            _ => GitInfo::default(),
        };
    };
    describe(cwd, top, git_dir, common, Some(head))
}

/// At `common.parent().and_then(name_of).or_else(|| …`: `<main checkout>/.git` is the common dir of
/// every linked worktree.
fn describe(cwd: &Path, top: &str, git_dir: &str, common: &str, head: Option<&str>) -> GitInfo {
    let top = absolute(cwd, top);
    let (git_dir, common) = (absolute(cwd, git_dir), absolute(cwd, common));
    let linked = git_dir != common;
    let repo = if linked {
        common.parent().and_then(name_of).or_else(|| name_of(&top))
    } else {
        name_of(&top)
    };
    GitInfo {
        repo,
        branch: head
            .filter(|h| !h.is_empty() && *h != "HEAD")
            .map(str::to_owned),
        worktree: linked.then(|| name_of(&top)).flatten(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=kiln", "-c", "user.email=kiln@example.test"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn have_git() -> bool {
        Command::new("git")
            .arg("--version")
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    /// At `git(&wt, &["checkout", "--detach"]);`: Detached HEAD has no branch.
    #[test]
    fn repo_branch_and_linked_worktree() {
        if !have_git() {
            eprintln!("skipped: git is not installed");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("my-repo");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init"]);
        git(&main, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        git(&main, &["commit", "--allow-empty", "-m", "init"]);
        let sub = main.join("src");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(
            probe(&sub),
            GitInfo {
                repo: Some("my-repo".into()),
                branch: Some("main".into()),
                worktree: None
            }
        );
        let wt = tmp.path().join("feature-wt");
        git(
            &main,
            &["worktree", "add", "-b", "feature", wt.to_str().unwrap()],
        );
        assert_eq!(
            probe(&wt),
            GitInfo {
                repo: Some("my-repo".into()),
                branch: Some("feature".into()),
                worktree: Some("feature-wt".into())
            }
        );
        git(&wt, &["checkout", "--detach"]);
        assert_eq!(probe(&wt).branch, None);
        assert_eq!(probe(&wt).worktree.as_deref(), Some("feature-wt"));
    }

    /// At `if probe(tmp.path()) != GitInfo::default()`: A temp dir is not inside a repository on CI
    /// runners; skip if the host disagrees.
    #[test]
    fn outside_a_repository_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        if probe(tmp.path()) != GitInfo::default() {
            eprintln!("skipped: the temp dir is inside a repository");
        }
        assert_eq!(probe(&tmp.path().join("missing")), GitInfo::default());
    }
}
