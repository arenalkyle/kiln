//! The open pull request's base branch, asked of the `gh` command line. Every way it can fail
//! (not installed, not signed in, no pull request, too slow) just means "no answer".

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::git::{SHORT, git};

/// How long `gh` gets.
const LIMIT: Duration = Duration::from_secs(10);
/// How long an answer, also "none", is kept.
pub const PR_BASE_TTL: Duration = Duration::from_secs(300);

/// The base branch of the open pull request of the branch checked out at `root`. `command` is
/// `gh` and any arguments that go before its own. A repository without a remote has no pull
/// request and `gh` is not run.
///
/// At `cmd.creation_flags(0x0800_0000);`: CREATE_NO_WINDOW
///
/// At `loop`: The answer is one short line, so it cannot fill the pipe before the exit.
pub fn pr_base(command: &[&str], root: &Path) -> Option<String> {
    let remotes = git(root, ["remote"], &[], SHORT).ok()?;
    if remotes.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let (program, lead) = command.split_first()?;
    let mut cmd = Command::new(program);
    cmd.args(lead)
        .args(["pr", "view", "--json", "state,baseRefName"])
        .current_dir(root)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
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
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if start.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    parse(&out)
}

fn parse(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    if v.get("state")?.as_str()? != "OPEN" {
        return None;
    }
    let base = v.get("baseRefName")?.as_str()?;
    (!base.is_empty()).then(|| base.to_owned())
}

/// Answers of [`pr_base`], by repository and branch.
#[derive(Debug, Default)]
pub struct PrBases {
    known: HashMap<(PathBuf, String), (Instant, Option<String>)>,
}

impl PrBases {
    /// The kept answer; `None` when it has to be asked (again).
    pub fn fresh(&self, root: &Path, branch: &str, now: Instant) -> bool {
        self.known
            .get(&(root.to_path_buf(), branch.to_owned()))
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) < PR_BASE_TTL)
    }

    /// The last answer, however old.
    pub fn get(&self, root: &Path, branch: &str) -> Option<&str> {
        self.known
            .get(&(root.to_path_buf(), branch.to_owned()))?
            .1
            .as_deref()
    }

    pub fn store(&mut self, root: &Path, branch: &str, base: Option<String>, now: Instant) {
        self.known
            .insert((root.to_path_buf(), branch.to_owned()), (now, base));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_open_pull_request_has_a_base() {
        let open = r#"{"baseRefName":"dev","state":"OPEN"}"#;
        assert_eq!(parse(open), Some("dev".into()));
        assert_eq!(parse(r#"{"baseRefName":"dev","state":"MERGED"}"#), None);
        assert_eq!(parse("no pull requests found"), None);
    }

    #[test]
    fn answers_expire_and_are_kept_per_branch() {
        let mut bases = PrBases::default();
        let now = Instant::now();
        let root = Path::new("/r");
        assert!(!bases.fresh(root, "a", now));
        bases.store(root, "a", Some("dev".into()), now);
        assert!(bases.fresh(root, "a", now) && !bases.fresh(root, "b", now));
        assert!(!bases.fresh(root, "a", now + PR_BASE_TTL));
        assert_eq!(bases.get(root, "a"), Some("dev"));
        assert_eq!(bases.get(root, "b"), None);
    }
}
