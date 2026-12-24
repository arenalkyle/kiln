//! Git for Sessions (ADR-0005): snapshots of the working tree at Session start and end, diffs
//! between snapshots. A linked worktree (made by the user or an agent) is a repository path
//! like any other.
//!
//! Everything runs the `git` command line with a time limit; call it off the UI thread. Kiln
//! never touches the user's index, working tree, stash list or `HEAD`.

pub mod diff;
pub mod overview;
pub mod patch;
pub mod report;
pub mod snapshot;
pub mod worktree;

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

/// Quick plumbing commands (`rev-parse`, `update-ref`, ...).
pub(crate) const SHORT: Duration = Duration::from_secs(20);
/// Commands that may read many files or write a checkout.
pub(crate) const LONG: Duration = Duration::from_secs(180);

static EXTRA_ENV: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();

/// Environment added to every `git` run, once per process. Tests use it to point
/// `GIT_CONFIG_GLOBAL` at a scratch file and set `GIT_CONFIG_NOSYSTEM`, so the user's own git
/// configuration never leaks in. Returns false when it was set already.
pub fn set_extra_env(env: Vec<(OsString, OsString)>) -> bool {
    EXTRA_ENV.set(env).is_ok()
}

/// Runs `git <args>` in `dir` and returns its stdout. A non-zero exit, a spawn failure and a
/// timeout are errors carrying git's own message.
///
/// At `cmd.creation_flags(0x0800_0000);`: CREATE_NO_WINDOW
///
/// At `let drain = |mut pipe: Box<dyn Read + Send>|`: Drained on threads so a chatty command cannot
/// fill a pipe and stall.
pub(crate) fn git<I, S>(
    dir: &Path,
    args: I,
    env: &[(&str, &OsStr)],
    limit: Duration,
) -> Result<Vec<u8>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let args: Vec<OsString> = args.into_iter().map(|a| a.as_ref().to_owned()).collect();
    let name = {
        let mut words = args.iter().map(|a| a.to_string_lossy().into_owned());
        let mut name = String::new();
        while let Some(a) = words.next() {
            if a == "--git-dir" {
                words.next();
            } else if !a.starts_with('-') {
                name = a;
                break;
            }
        }
        name
    };
    let mut cmd = Command::new("git");
    cmd.args(["-c", "core.fsmonitor=false", "-c", "commit.gpgsign=false"])
        .args(["-c", "core.quotepath=off"])
        .args(&args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        cmd.env_remove(var);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0");
    for (k, v) in EXTRA_ENV.get().into_iter().flatten() {
        cmd.env(k, v);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| Error::Git(format!("cannot run git: {e}")))?;
    let drain = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    };
    let out = child.stdout.take().map(|p| drain(Box::new(p)));
    let err = child.stderr.take().map(|p| drain(Box::new(p)));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = out.and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr = err.and_then(|h| h.join().ok()).unwrap_or_default();
    match status {
        None => Err(Error::Git(format!(
            "git {name} timed out after {} s",
            limit.as_secs()
        ))),
        Some(s) if s.success() => Ok(stdout),
        Some(_) => {
            let text = String::from_utf8_lossy(&stderr);
            let msg = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .take(3)
                .collect::<Vec<_>>()
                .join("; ");
            Err(Error::Git(format!("git {name}: {msg}")))
        }
    }
}

/// `git <args>` against a repository's common git dir, without a working tree (objects and refs
/// only). Runs inside that directory, which exists as long as the repository does.
pub(crate) fn git_in_dir<I, S>(common: &Path, args: I, limit: Duration) -> Result<Vec<u8>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut full: Vec<OsString> = vec!["--git-dir".into(), common.as_os_str().to_owned()];
    full.extend(args.into_iter().map(|a| a.as_ref().to_owned()));
    git(common, full, &[], limit)
}

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

/// Canonical form of a path as git printed it: symlinks resolved, and no `\\?\` prefix on
/// Windows, so two spellings of one folder compare equal and paths read well.
pub(crate) fn clean_path(raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    let p = std::fs::canonicalize(&p).unwrap_or(p);
    strip_verbatim(p)
}

#[cfg(windows)]
fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

#[cfg(not(windows))]
fn strip_verbatim(p: PathBuf) -> PathBuf {
    p
}

/// Where a directory sits in git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    /// Root of this working tree (a linked worktree has its own).
    pub toplevel: PathBuf,
    /// This working tree's git dir (holds its index).
    pub git_dir: PathBuf,
    /// The git dir shared by the main checkout and every linked worktree (objects, refs).
    pub common_dir: PathBuf,
}

impl RepoInfo {
    /// The main checkout: the parent of `<main>/.git`, or `toplevel` for unusual layouts.
    pub fn main_checkout(&self) -> PathBuf {
        match (self.common_dir.file_name(), self.common_dir.parent()) {
            (Some(n), Some(parent)) if n == ".git" => parent.to_path_buf(),
            _ => self.toplevel.clone(),
        }
    }

    pub fn is_linked(&self) -> bool {
        self.git_dir != self.common_dir
    }
}

/// Describes the repository containing `dir`; `None` when `dir` is missing or not inside a
/// working tree (a bare repository counts as none).
pub fn repo_info(dir: &Path) -> Result<Option<RepoInfo>> {
    if !dir.is_dir() {
        return Ok(None);
    }
    let out = match git(
        dir,
        [
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-dir",
            "--git-common-dir",
        ],
        &[],
        SHORT,
    ) {
        Ok(out) => out,
        Err(Error::Git(m))
            if m.contains("not a git repository") || m.contains("must be run in a work tree") =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let text = text(&out);
    let lines: Vec<&str> = text.lines().collect();
    let [top, git_dir, common] = lines.as_slice() else {
        return Err(Error::Git(format!("unexpected rev-parse output {text:?}")));
    };
    Ok(Some(RepoInfo {
        toplevel: clean_path(top),
        git_dir: clean_path(git_dir),
        common_dir: clean_path(common),
    }))
}

/// The commit `HEAD` points at; `None` in a repository without commits.
pub fn head_commit(dir: &Path) -> Option<String> {
    git(
        dir,
        ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        &[],
        SHORT,
    )
    .ok()
    .map(|o| text(&o))
    .filter(|h| !h.is_empty())
}
