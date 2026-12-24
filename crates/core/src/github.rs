//! Pull requests through the `gh` command line. Every call has a time limit and a typed error.
//! Kiln stores no token: `gh` keeps the sign-in.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::Value;

/// How long one `gh` call gets.
pub const LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GhError {
    #[error("gh is not installed")]
    NotInstalled,
    #[error("gh is not signed in: {0}")]
    NotSignedIn(String),
    #[error("no access: {0}")]
    NoAccess(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("gh did not answer within {0} s")]
    Timeout(u64),
    /// Anything else, in GitHub's words.
    #[error("{0}")]
    Failed(String),
}

pub type GhResult<T> = std::result::Result<T, GhError>;

/// A pull request: `owner/name` (or `host/owner/name`) and its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrRef {
    pub repo: String,
    pub number: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrView {
    pub title: String,
    pub state: PrState,
    pub base: String,
    /// The head commit.
    pub head: String,
    pub added: u64,
    pub removed: u64,
    pub files: u64,
    /// GitHub says it cannot be merged: a draft, conflicts or a branch rule.
    pub unmergeable: bool,
}

/// How many checks are in which state. A skipped check counts as none, a cancelled one as failed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checks {
    pub passed: u64,
    pub failed: u64,
    pub pending: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    fn flag(self) -> &'static str {
        match self {
            Self::Merge => "--merge",
            Self::Squash => "--squash",
            Self::Rebase => "--rebase",
        }
    }
}

/// A pull request to open.
#[derive(Debug, Clone)]
pub struct NewPr {
    pub repo: String,
    pub head: String,
    pub base: String,
    pub title: String,
    pub body: String,
}

/// What Kiln asks of GitHub.
pub trait GitHub {
    fn view(&self, pr: &PrRef) -> GhResult<PrView>;
    fn checks(&self, pr: &PrRef) -> GhResult<Checks>;
    fn create(&self, new: &NewPr) -> GhResult<PrRef>;
    fn edit_base(&self, pr: &PrRef, base: &str) -> GhResult<()>;
    /// The method the repository's settings ask for.
    fn merge_method(&self, repo: &str) -> GhResult<MergeMethod>;
    /// Merges only if the head commit is still `head`.
    fn merge(&self, pr: &PrRef, method: MergeMethod, head: &str) -> GhResult<()>;
    /// Closes the pull request and keeps its branch.
    fn close(&self, pr: &PrRef) -> GhResult<()>;

    /// Whether GitHub says it can be merged; `None` while it does not know yet.
    fn mergeable(&self, _pr: &PrRef) -> GhResult<Option<bool>> {
        Ok(None)
    }

    /// The open pull request whose head is `branch`.
    fn open_for(&self, _repo: &str, _branch: &str) -> GhResult<Option<PrRef>> {
        Ok(None)
    }

    /// Whether an open pull request has `branch` as its base. Unknown counts as yes.
    fn based_on(&self, _repo: &str, _branch: &str) -> GhResult<bool> {
        Ok(true)
    }

    /// The failed checks: each one's name and its log, empty when GitHub keeps none.
    fn failures(&self, _pr: &PrRef) -> GhResult<Vec<(String, String)>> {
        Ok(Vec::new())
    }
}

/// [`GitHub`] by running `gh`.
#[derive(Debug, Clone)]
pub struct GhCli {
    /// `gh` and any arguments that go before its own.
    pub command: Vec<String>,
    pub limit: Duration,
}

impl Default for GhCli {
    fn default() -> Self {
        Self {
            command: vec!["gh".to_owned()],
            limit: LIMIT,
        }
    }
}

struct Output {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl GhCli {
    /// The pipes are drained on threads; their answers are awaited only up to the limit, since a
    /// child of `gh` can keep a pipe open.
    fn output(&self, args: &[&str]) -> GhResult<Output> {
        let (program, lead) = self.command.split_first().ok_or(GhError::NotInstalled)?;
        let mut cmd = Command::new(program);
        cmd.args(lead)
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => GhError::NotInstalled,
            _ => GhError::Failed(format!("cannot run gh: {e}")),
        })?;
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            let (send, receive) = mpsc::channel();
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_end(&mut buf);
                }
                let _ = send.send(String::from_utf8_lossy(&buf).into_owned());
            });
            receive
        };
        let out = drain(child.stdout.take().map(|p| Box::new(p) as _));
        let err = drain(child.stderr.take().map(|p| Box::new(p) as _));
        let start = Instant::now();
        let timeout = || GhError::Timeout(self.limit.as_secs());
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < self.limit => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(timeout());
                }
            }
        };
        let left = || self.limit.saturating_sub(start.elapsed());
        Ok(Output {
            code: status.code(),
            stdout: out.recv_timeout(left()).map_err(|_| timeout())?,
            stderr: err.recv_timeout(left()).map_err(|_| timeout())?,
        })
    }

    fn run(&self, args: &[&str]) -> GhResult<String> {
        let out = self.output(args)?;
        match out.code {
            Some(0) => Ok(out.stdout),
            code => Err(classify(code, &out.stderr)),
        }
    }
}

/// The error behind a failed call. `gh` exits with 4 when it needs a sign-in.
fn classify(code: Option<i32>, stderr: &str) -> GhError {
    let words = stderr.trim().to_owned();
    let lower = words.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
    if code == Some(4) || has(&["gh auth login", "http 401", "bad credentials"]) {
        GhError::NotSignedIn(words)
    } else if has(&[
        "http 403",
        "resource not accessible",
        "does not have the correct permissions",
        "must have admin",
        "saml enforcement",
    ]) {
        GhError::NoAccess(words)
    } else if has(&[
        "could not resolve to a",
        "http 404",
        "no pull requests found",
    ]) {
        GhError::NotFound(words)
    } else if words.is_empty() {
        GhError::Failed("gh failed without a message".to_owned())
    } else {
        GhError::Failed(words)
    }
}

fn unreadable() -> GhError {
    GhError::Failed("gh gave an answer Kiln cannot read".to_owned())
}

fn json(text: &str) -> GhResult<Value> {
    serde_json::from_str(text.trim()).map_err(|_| unreadable())
}

const VIEW_FIELDS: &str = "title,state,isDraft,baseRefName,headRefOid,additions,deletions,changedFiles,\
     mergeable,mergeStateStatus";

fn parse_view(text: &str) -> GhResult<PrView> {
    let v = json(text)?;
    let word = |k: &str| v[k].as_str().ok_or_else(unreadable);
    let count = |k: &str| v[k].as_u64().ok_or_else(unreadable);
    Ok(PrView {
        title: word("title")?.to_owned(),
        state: match word("state")? {
            "OPEN" => PrState::Open,
            "MERGED" => PrState::Merged,
            "CLOSED" => PrState::Closed,
            _ => return Err(unreadable()),
        },
        base: word("baseRefName")?.to_owned(),
        head: word("headRefOid")?.to_owned(),
        added: count("additions")?,
        removed: count("deletions")?,
        files: count("changedFiles")?,
        unmergeable: v["isDraft"] == true
            || v["mergeable"] == "CONFLICTING"
            || matches!(
                v["mergeStateStatus"].as_str(),
                Some("BLOCKED" | "DIRTY" | "DRAFT")
            ),
    })
}

fn parse_checks(text: &str) -> GhResult<Checks> {
    let v = json(text)?;
    let mut checks = Checks::default();
    for check in v.as_array().ok_or_else(unreadable)? {
        match check["bucket"].as_str() {
            Some("pass") => checks.passed += 1,
            Some("skipping") => {}
            Some("fail" | "cancel") => checks.failed += 1,
            _ => checks.pending += 1,
        }
    }
    Ok(checks)
}

fn parse_method(text: &str) -> GhResult<MergeMethod> {
    let v = json(text)?;
    let allowed = [
        (MergeMethod::Squash, "SQUASH", "squashMergeAllowed"),
        (MergeMethod::Merge, "MERGE", "mergeCommitAllowed"),
        (MergeMethod::Rebase, "REBASE", "rebaseMergeAllowed"),
    ];
    let open = || allowed.iter().filter(|(_, _, key)| v[*key] != false);
    open()
        .find(|(_, name, _)| v["viewerDefaultMergeMethod"] == *name)
        .or_else(|| open().next())
        .map(|(method, _, _)| *method)
        .ok_or_else(|| GhError::Failed("the repository allows no way to merge".to_owned()))
}

/// The number at the end of the URL `gh pr create` prints.
fn parse_created(text: &str) -> GhResult<u64> {
    text.split_whitespace()
        .rev()
        .find_map(|w| w.rsplit_once("/pull/")?.1.parse().ok())
        .ok_or_else(unreadable)
}

impl GitHub for GhCli {
    fn view(&self, pr: &PrRef) -> GhResult<PrView> {
        let n = pr.number.to_string();
        parse_view(&self.run(&["pr", "view", &n, "--repo", &pr.repo, "--json", VIEW_FIELDS])?)
    }

    /// `gh pr checks` also exits with an error when a check failed or is still running, and when
    /// there is none.
    fn checks(&self, pr: &PrRef) -> GhResult<Checks> {
        let n = pr.number.to_string();
        let out = self.output(&["pr", "checks", &n, "--repo", &pr.repo, "--json", "bucket"])?;
        if out.stdout.trim_start().starts_with('[') {
            parse_checks(&out.stdout)
        } else if out.stderr.contains("no checks reported") {
            Ok(Checks::default())
        } else {
            Err(classify(out.code, &out.stderr))
        }
    }

    fn create(&self, new: &NewPr) -> GhResult<PrRef> {
        let out = self.run(&[
            "pr", "create", "--repo", &new.repo, "--head", &new.head, "--base", &new.base,
            "--title", &new.title, "--body", &new.body,
        ])?;
        Ok(PrRef {
            repo: new.repo.clone(),
            number: parse_created(&out)?,
        })
    }

    fn edit_base(&self, pr: &PrRef, base: &str) -> GhResult<()> {
        let n = pr.number.to_string();
        self.run(&["pr", "edit", &n, "--repo", &pr.repo, "--base", base])?;
        Ok(())
    }

    fn merge_method(&self, repo: &str) -> GhResult<MergeMethod> {
        let fields =
            "viewerDefaultMergeMethod,mergeCommitAllowed,squashMergeAllowed,rebaseMergeAllowed";
        parse_method(&self.run(&["repo", "view", repo, "--json", fields])?)
    }

    fn merge(&self, pr: &PrRef, method: MergeMethod, head: &str) -> GhResult<()> {
        let n = pr.number.to_string();
        self.run(&[
            "pr",
            "merge",
            &n,
            "--repo",
            &pr.repo,
            method.flag(),
            "--match-head-commit",
            head,
        ])?;
        Ok(())
    }

    fn close(&self, pr: &PrRef) -> GhResult<()> {
        let n = pr.number.to_string();
        self.run(&["pr", "close", &n, "--repo", &pr.repo])?;
        Ok(())
    }

    fn mergeable(&self, pr: &PrRef) -> GhResult<Option<bool>> {
        let n = pr.number.to_string();
        let fields = "isDraft,mergeable,mergeStateStatus";
        parse_mergeable(&self.run(&["pr", "view", &n, "--repo", &pr.repo, "--json", fields])?)
    }

    fn open_for(&self, repo: &str, branch: &str) -> GhResult<Option<PrRef>> {
        let out = self.run(&[
            "pr", "list", "--repo", repo, "--head", branch, "--state", "open", "--json", "number",
        ])?;
        Ok(json(&out)?[0]["number"].as_u64().map(|number| PrRef {
            repo: repo.to_owned(),
            number,
        }))
    }

    fn based_on(&self, repo: &str, branch: &str) -> GhResult<bool> {
        let out = self.run(&[
            "pr", "list", "--repo", repo, "--base", branch, "--state", "open", "--json", "number",
        ])?;
        Ok(json(&out)?.as_array().is_none_or(|a| !a.is_empty()))
    }

    fn failures(&self, pr: &PrRef) -> GhResult<Vec<(String, String)>> {
        let n = pr.number.to_string();
        let args = [
            "pr",
            "checks",
            &n,
            "--repo",
            &pr.repo,
            "--json",
            "bucket,name,link",
        ];
        let out = self.output(&args)?;
        if !out.stdout.trim_start().starts_with('[') {
            return Err(classify(out.code, &out.stderr));
        }
        let all = json(&out.stdout)?;
        Ok(all
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| matches!(c["bucket"].as_str(), Some("fail" | "cancel")))
            .map(|c| {
                let name = c["name"].as_str().unwrap_or("a check").to_owned();
                let log = job_of(c["link"].as_str().unwrap_or_default())
                    .and_then(|job| {
                        let args = [
                            "run",
                            "view",
                            "--repo",
                            &pr.repo,
                            "--job",
                            job,
                            "--log-failed",
                        ];
                        self.run(&args).ok()
                    })
                    .unwrap_or_default();
                (name, log)
            })
            .collect())
    }
}

/// The job id of a GitHub Actions check link, `.../actions/runs/<run>/job/<job>`.
fn job_of(link: &str) -> Option<&str> {
    let (run, job) = link.split_once("/actions/runs/")?.1.split_once("/job/")?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let job = job.split(['?', '#']).next()?;
    (digits(run) && digits(job)).then_some(job)
}

fn parse_mergeable(text: &str) -> GhResult<Option<bool>> {
    let v = json(text)?;
    let state = v["mergeStateStatus"].as_str();
    if v["isDraft"] == true || v["mergeable"] == "CONFLICTING" {
        return Ok(Some(false));
    }
    Ok(match (v["mergeable"].as_str(), state) {
        (Some("MERGEABLE"), Some("CLEAN" | "HAS_HOOKS" | "UNSTABLE")) => Some(true),
        (_, None | Some("UNKNOWN")) | (Some("UNKNOWN"), _) => None,
        _ => Some(false),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn recorded_answers_are_read() {
        let view = r#"{"additions":5,"baseRefName":"main","changedFiles":1,"deletions":4,"headRefOid":"cfb08abd013213772d9ccd7cdc5041cef88d1cf6","isDraft":false,"mergeStateStatus":"UNKNOWN","mergeable":"UNKNOWN","state":"MERGED","title":"docs: status"}"#;
        let v = parse_view(view).unwrap();
        assert_eq!(v.state, PrState::Merged);
        assert_eq!((v.added, v.removed, v.files), (5, 4, 1));
        assert!(!v.unmergeable);
        let dirty = view.replace(r#""UNKNOWN","mergeable""#, r#""DIRTY","mergeable""#);
        assert!(parse_view(&dirty).unwrap().unmergeable);

        let checks = r#"[{"bucket":"pass"},{"bucket":"skipping"},{"bucket":"fail"},{"bucket":"cancel"},{"bucket":"pending"}]"#;
        assert_eq!(
            parse_checks(checks).unwrap(),
            Checks {
                passed: 1,
                failed: 2,
                pending: 1
            }
        );
        let skipped = parse_checks(r#"[{"bucket":"skipping"},{"bucket":"skipping"}]"#).unwrap();
        assert_eq!(skipped, Checks::default(), "nothing passed");

        let repo = r#"{"mergeCommitAllowed":true,"rebaseMergeAllowed":true,"squashMergeAllowed":true,"viewerDefaultMergeMethod":"MERGE"}"#;
        assert_eq!(parse_method(repo).unwrap(), MergeMethod::Merge);
        let off = repo.replace(
            r#""mergeCommitAllowed":true"#,
            r#""mergeCommitAllowed":false"#,
        );
        assert_eq!(parse_method(&off).unwrap(), MergeMethod::Squash);

        let url = "https://github.com/acme/widget/pull/12\n";
        assert_eq!(parse_created(url).unwrap(), 12);
        assert!(parse_view("{}").is_err() && parse_created("done").is_err());
    }

    #[test]
    fn errors_are_typed() {
        let kind = |code, text: &str| classify(Some(code), text);
        let missing = "GraphQL: Could not resolve to a PullRequest with the number of 9999. (repository.pullRequest)";
        assert!(matches!(kind(1, missing), GhError::NotFound(_)));
        let signed_out = "To get started with GitHub CLI, please run:  gh auth login";
        assert!(matches!(kind(4, signed_out), GhError::NotSignedIn(_)));
        let denied = "GraphQL: octocat does not have the correct permissions to execute `MergePullRequest` (mergePullRequest)";
        assert!(matches!(kind(1, denied), GhError::NoAccess(_)));
        assert_eq!(
            kind(1, "Pull request is not mergeable\n"),
            GhError::Failed("Pull request is not mergeable".into())
        );
    }

    fn cli(command: &[&str], limit: Duration) -> GhCli {
        GhCli {
            command: command.iter().map(|s| (*s).to_owned()).collect(),
            limit,
        }
    }

    /// The arguments `call` gives `gh`: a fake prints each on a line of stderr and fails.
    fn argv(call: impl FnOnce(&GhCli) -> GhResult<()>) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let command: Vec<String> = if cfg!(windows) {
            let script = dir.path().join("gh.ps1");
            std::fs::write(
                &script,
                "foreach ($a in $args) { [Console]::Error.WriteLine($a) }\nexit 1\n",
            )
            .unwrap();
            [
                "powershell.exe",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script.to_string_lossy(),
            ]
            .map(str::to_owned)
            .into()
        } else {
            ["sh", "-c", "printf '%s\\n' \"$@\" >&2; exit 1", "gh"]
                .map(str::to_owned)
                .into()
        };
        let gh = GhCli {
            command,
            limit: LIMIT,
        };
        match call(&gh) {
            Err(GhError::Failed(words)) => words.lines().map(str::to_owned).collect(),
            other => panic!("the fake did not answer: {other:?}"),
        }
    }

    #[test]
    fn changing_calls_give_gh_these_arguments() {
        let pr = PrRef {
            repo: "acme/widget".into(),
            number: 7,
        };
        let new = NewPr {
            repo: "acme/widget".into(),
            head: "topic".into(),
            base: "main".into(),
            title: "feat: two words".into(),
            body: "Adds widgets.".into(),
        };
        assert_eq!(
            argv(|gh| gh.create(&new).map(drop)),
            [
                "pr",
                "create",
                "--repo",
                "acme/widget",
                "--head",
                "topic",
                "--base",
                "main",
                "--title",
                "feat: two words",
                "--body",
                "Adds widgets.",
            ]
        );
        assert_eq!(
            argv(|gh| gh.edit_base(&pr, "dev")),
            ["pr", "edit", "7", "--repo", "acme/widget", "--base", "dev"]
        );
        for (method, flag) in [
            (MergeMethod::Squash, "--squash"),
            (MergeMethod::Merge, "--merge"),
            (MergeMethod::Rebase, "--rebase"),
        ] {
            assert_eq!(
                argv(|gh| gh.merge(&pr, method, "aaa")),
                [
                    "pr",
                    "merge",
                    "7",
                    "--repo",
                    "acme/widget",
                    flag,
                    "--match-head-commit",
                    "aaa",
                ]
            );
        }
        assert_eq!(
            argv(|gh| gh.close(&pr)),
            ["pr", "close", "7", "--repo", "acme/widget"]
        );
    }

    #[test]
    fn a_missing_and_a_hanging_gh_are_errors() {
        let pr = PrRef {
            repo: "acme/widget".into(),
            number: 1,
        };
        let none = cli(&["kiln-no-such-gh"], LIMIT);
        assert_eq!(none.view(&pr), Err(GhError::NotInstalled));
        let slow: &[&str] = if cfg!(windows) {
            &[
                "powershell.exe",
                "-NoProfile",
                "-Command",
                "Start-Sleep 20; #",
            ]
        } else {
            &["sh", "-c", "exec sleep 20"]
        };
        let hung = cli(slow, Duration::from_secs(1));
        assert_eq!(hung.close(&pr), Err(GhError::Timeout(1)));
    }
}
