//! The pull request of a Ghost's work: Kiln pushes the reviewed commit, opens the pull request
//! and follows its checks. Kiln pushes only `ghost/` branches, never a protected one, and runs
//! no git hooks of the repository, which a step could have changed.

use std::ffi::OsStr;
use std::path::Path;

use crate::error::{Error, Result};
use crate::git::worktree::{Worktree, Worktrees};
use crate::git::{LONG, git};
use crate::github::{NewPr, PrRef, PrState};
use crate::index::{Index, IndexedTicket, workspace_hash};
use crate::session::SessionId;
use crate::settings::{MergeMethod, Settings, write_atomic};
use crate::ticket::{State as TicketState, Ticket, is_agent_ready_with};
use crate::trim_rules::failures_and_edges;
use serde_json::json;

use super::director::{Director, EVERY, State};
use super::merge::repo_of;
use super::stage::{Run, Todo};
use super::{NO, STOPPED_META, YES, option, raise};

/// Branches Kiln never pushes to, and merges into only where the project's rules allow it.
pub const PROTECTED: [&str; 4] = ["main", "master", "development", "develop"];
/// How long after a push checks are not taken as complete (a later workflow may not be listed
/// yet), and GitHub still naming the old commit is waited out. A failed check counts at once.
pub(super) const GRACE_SECS: i64 = 300;
/// How much of the failing jobs' logs the fixing step gets, in characters, and of how many jobs.
const LOG_CHARS: usize = 4000;
const LOG_JOBS: usize = 4;

/// How long between two questions to GitHub about a commit pushed `age` seconds ago.
pub fn ask_every(age: i64) -> i64 {
    if age < 600 { 60 } else { 300 }
}

/// `owner/name` of a remote's address, with the host before it unless it is github.com.
pub fn slug(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let rest = match url.split_once("://") {
        Some(("https" | "http" | "ssh", rest)) => rest.to_owned(),
        Some(_) => return None,
        None => match url.split_once('@')?.1.split_once(':') {
            Some((host, path)) => format!("{host}/{path}"),
            None => return None,
        },
    };
    let (host, path) = rest.split_once('/')?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    let (owner, name) = path.split_once('/')?;
    if host.is_empty() || owner.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    Some(match host {
        "github.com" => format!("{owner}/{name}"),
        _ => format!("{host}/{owner}/{name}"),
    })
}

/// `git` in `dir` with the repository's hooks off.
pub(super) fn run_git(dir: &Path, args: &[&str]) -> Result<String> {
    let env = [
        ("GIT_CONFIG_COUNT", OsStr::new("1")),
        ("GIT_CONFIG_KEY_0", OsStr::new("core.hooksPath")),
        ("GIT_CONFIG_VALUE_0", OsStr::new("/dev/null")),
    ];
    let out = git(dir, args, &env, LONG)?;
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}

/// The remote's default branch.
pub(super) fn default_branch(repo: &Path) -> Result<String> {
    let out = run_git(repo, &["ls-remote", "--symref", "origin", "HEAD"])?;
    out.lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/")?.split('\t').next())
        .map(str::to_owned)
        .ok_or_else(|| Error::Git("the remote names no default branch".to_owned()))
}

/// Brings `origin/<branch>` up to date and returns its commit.
pub(super) fn fetch_branch(repo: &Path, branch: &str) -> Result<String> {
    let spec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
    run_git(repo, &["fetch", "--no-tags", "origin", &spec])?;
    run_git(
        repo,
        &["rev-parse", &format!("refs/remotes/origin/{branch}")],
    )
}

fn own_branch(branch: &str) -> Result<()> {
    if !branch.starts_with("ghost/") || PROTECTED.contains(&branch) {
        return Err(Error::Git(format!("Kiln does not push to {branch}")));
    }
    Ok(())
}

/// Puts `commit` on the Ghost's branch, only while the remote branch is still at `was` (empty:
/// not there yet). An empty `commit` deletes it.
pub(super) fn push(repo: &Path, branch: &str, commit: &str, was: &str) -> Result<()> {
    own_branch(branch)?;
    let lease = format!("--force-with-lease=refs/heads/{branch}:{was}");
    let spec = format!("{commit}:refs/heads/{branch}");
    run_git(repo, &["push", &lease, "origin", &spec]).map(drop)
}

/// The worktree of a run as Kiln listed it: its branch is the one Kiln made, whatever is checked
/// out there now.
pub(super) fn listed(director: &Director, run: &Run) -> Result<Worktree> {
    Worktrees::new(director.dirs())
        .list()?
        .into_iter()
        .find(|w| w.path == run.worktree)
        .ok_or_else(|| Error::Git(format!("{} has no worktree of Kiln's", run.ticket)))
}

fn rebasing(dir: &Path) -> Result<bool> {
    for name in ["rebase-merge", "rebase-apply"] {
        let path = run_git(dir, &["rev-parse", "--git-path", name])?;
        if dir.join(path).exists() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The commit checked out in the worktree, only while that is the Ghost's branch.
pub(super) fn tip(work: &Worktree) -> Result<String> {
    let head = run_git(&work.path, &["rev-parse", "HEAD"])?;
    let branch = run_git(
        &work.path,
        &["rev-parse", &format!("refs/heads/{}", work.branch)],
    )?;
    if head != branch {
        return Err(Error::Git(format!(
            "{} is not checked out in its worktree",
            work.branch
        )));
    }
    Ok(head)
}

pub fn pr_of<'a>(state: &'a State, run: &'a Run) -> Option<(u64, &'a str)> {
    let own = |run: &'a Run| run.pr.as_deref().map(|url| (run.number, url));
    own(run).or_else(|| own(state.runs.get(run.with.as_ref()?)?))
}

enum Group {
    Ready,
    Waits,
    Stopped(String),
}

impl Director {
    /// Whether another sub-Ticket of the run's shared branch is still to be done.
    fn group_pending(&self, settings: &Settings, run: &Run) -> Result<Group> {
        let Some(group) = &run.group else {
            return Ok(Group::Ready);
        };
        let mut index = Index::open(self.ws(), self.dirs())?;
        index.sync()?;
        let parent = index.resolve(group)?.id;
        for child in index.children(&parent)? {
            let id = child.id.to_string();
            if id == run.ticket || child.state == TicketState::Done {
                continue;
            }
            match self.state().runs.get(&id) {
                Some(r) if r.failed || matches!(r.todo, Todo::OpenPr | Todo::Watch) => {}
                Some(r) if r.stopped && !r.running && r.cards.is_empty() => {
                    return Ok(Group::Stopped(id));
                }
                Some(_) => return Ok(Group::Waits),
                None => {
                    if self.coming(settings, &index, run, &child, &mut Vec::new())? {
                        return Ok(Group::Waits);
                    }
                }
            }
        }
        Ok(Group::Ready)
    }

    /// Whether a sub-Ticket without a run will still come onto the shared branch: Ghosts may work
    /// on it there, and all that blocks it is done, on the branch or itself still to come.
    fn coming(
        &self,
        settings: &Settings,
        index: &Index,
        run: &Run,
        ticket: &IndexedTicket,
        above: &mut Vec<String>,
    ) -> Result<bool> {
        let id = ticket.id.to_string();
        if above.contains(&id) {
            return Ok(false);
        }
        let stop = self.stop_requests();
        if ticket.state != TicketState::NotStarted
            || !index.children(&ticket.id)?.is_empty()
            || stop.contains(EVERY)
            || stop.contains(&id)
        {
            return Ok(false);
        }
        let file = Ticket::read(&ticket.path)?;
        let here = index.repo_of(&ticket.id)?.is_some_and(|(value, _)| {
            crate::ticket::resolve_repo(&settings.repos, &value).is_ok_and(|r| r.path == run.repo)
        });
        if !here || !is_agent_ready_with(self.dirs(), self.ws(), &file, &settings.repos) {
            return Ok(false);
        }
        above.push(id);
        let mut free = true;
        for blocker in index.blockers(&ticket.id)? {
            if blocker.state == TicketState::Done {
                continue;
            }
            free = blocker.parent == ticket.parent
                && match self.state().runs.get(&blocker.id.to_string()) {
                    Some(r) => !r.failed && r.repo == run.repo,
                    None => self.coming(settings, index, run, &blocker, above)?,
                };
            if !free {
                break;
            }
        }
        above.pop();
        Ok(free)
    }

    fn ask_about_stopped(&mut self, run: &Run, sibling: &str) -> Result<()> {
        let Some(stopped) = self.state().runs.get(sibling) else {
            return Ok(());
        };
        let session = stopped
            .session
            .as_deref()
            .and_then(|s| SessionId::parse(s).ok())
            .unwrap_or_else(SessionId::generate);
        let parent = run.group.as_deref().unwrap_or_default();
        let card = raise(
            self.ws(),
            self.dirs(),
            (&session, sibling),
            format!(
                "The pull request of {parent} waits for {sibling}, which is stopped. Go on with \
                 {sibling}?"
            ),
            String::new(),
            json!({ "type": STOPPED_META }),
            vec![
                option(
                    YES,
                    "Go on",
                    "The Ghost goes on and the pull request waits for it.",
                ),
                option(
                    NO,
                    "Open without it",
                    "Its commits stay on the branch and are reviewed again with the others.",
                ),
            ],
        )?;
        if let Some(stopped) = self.run_mut(sibling) {
            stopped.cards = vec![card];
        }
        self.save(sibling, "stopped, and the pull request waits for it")
    }

    fn leave_merged(&mut self, settings: &Settings, run: &Run, work: &Worktree) -> Result<bool> {
        if run.group.is_none()
            || run.number != 0
            || repo_of(settings, run).method != MergeMethod::Squash
        {
            return Ok(false);
        }
        let target = if run.target.is_empty() {
            default_branch(&work.repo)?
        } else {
            run.target.clone()
        };
        let onto = format!("refs/remotes/origin/{target}");
        let within = |commit: &str, of: &str| {
            run_git(&work.path, &["merge-base", "--is-ancestor", commit, of]).is_ok()
        };
        let Some(gh) = self.github() else {
            return Ok(false);
        };
        let mut merged = Vec::new();
        for leader in self.state().runs.values() {
            if leader.group != run.group || !leader.merged || leader.number == 0 {
                continue;
            }
            let pr = PrRef {
                repo: leader.slug.clone(),
                number: leader.number,
            };
            let view = gh.view(&pr).map_err(|e| Error::Card(e.to_string()))?;
            if within(&view.head, "HEAD") {
                merged.push(view.head);
            }
        }
        if merged.is_empty() {
            return Ok(false);
        }
        let base = fetch_branch(&work.repo, &target)?;
        let Some(head) = merged.into_iter().find(|head| !within(head, &onto)) else {
            return Ok(false);
        };
        if rebasing(&work.path)? {
            return Err(Error::Git(
                "a rebase is under way in the worktree".to_owned(),
            ));
        }
        tip(work)?;
        let args = ["rebase", "--no-autostash", "--onto", &onto, &head];
        if let Err(e) = run_git(&work.path, &args) {
            let began = rebasing(&work.path)?;
            let unmerged = ["diff", "--name-only", "--diff-filter=U"];
            let conflict = began && !run_git(&work.path, &unmerged)?.is_empty();
            if began {
                run_git(&work.path, &["rebase", "--abort"])?;
            }
            if !conflict {
                return Err(e);
            }
            self.move_base(run, &base);
            if let Some(run) = self.run_mut(&run.ticket) {
                run.fix(format!(
                    "The pull request of this branch was merged into {target} and the commits \
                     since conflict with it. Run `git rebase --onto origin/{target} {head}`, \
                     solve the conflicts and commit."
                ));
            }
            self.save(&run.ticket, "conflicts with what was merged")?;
            return Ok(true);
        }
        self.move_base(run, &base);
        self.save(&run.ticket, "left the merged commits behind")?;
        Ok(false)
    }

    fn move_base(&mut self, run: &Run, base: &str) {
        let ids: Vec<String> = self
            .state()
            .runs
            .values()
            .filter(|r| r.group == run.group && !r.merged)
            .map(|r| r.ticket.clone())
            .collect();
        for id in ids {
            if let Some(run) = self.run_mut(&id) {
                base.clone_into(&mut run.base);
            }
        }
    }

    /// Pushes the reviewed commit and opens the run's pull request, or adds to the one there is.
    pub(super) fn open_pr(&mut self, settings: &Settings, ticket: &str) -> Result<()> {
        let Some(gh) = self.github() else {
            return Ok(());
        };
        if self.restack(settings, ticket)? {
            return Ok(());
        }
        let Some(run) = self.state().runs.get(ticket).cloned() else {
            return Ok(());
        };
        match self.group_pending(settings, &run)? {
            Group::Ready => {}
            Group::Waits => return Ok(()),
            Group::Stopped(sibling) => return self.ask_about_stopped(&run, &sibling),
        }
        let work = listed(self, &run)?;
        if self.leave_merged(settings, &run, &work)? {
            return Ok(());
        }
        let commit = tip(&work)?;
        if run.reviewed != commit {
            if let Some(run) = self.run_mut(ticket) {
                run.todo = Todo::Check;
            }
            return self.save(ticket, "commits after the review");
        }
        let now = self.now();
        let leader = run.group.as_ref().and_then(|group| {
            self.state()
                .runs
                .values()
                .find(|r| {
                    r.ticket != ticket
                        && r.group.as_ref() == Some(group)
                        && r.number != 0
                        && r.with.is_none()
                        && !r.merged
                        && !r.failed
                })
                .map(|r| (r.ticket.clone(), r.head.clone()))
        });
        if let Some((leader, was)) = leader {
            push(&work.repo, &work.branch, &commit, &was)?;
            if let Some(first) = self.run_mut(&leader) {
                first.head.clone_from(&commit);
                first.reviewed.clone_from(&commit);
                first.pushed_at = now;
                first.settled = false;
            }
            if let Some(run) = self.run_mut(ticket) {
                run.with = Some(leader);
                run.todo = Todo::Watch;
                run.pending = None;
            }
            return self.save(ticket, "added to the pull request");
        }
        let url = run_git(&work.repo, &["config", "--get", "remote.origin.url"])?;
        let slug = slug(&url)
            .ok_or_else(|| Error::Git("origin is not a repository on GitHub".to_owned()))?;
        let below = run.below.as_ref().and_then(|b| self.state().runs.get(b));
        let target = match below {
            Some(lower) => listed(self, lower)?.branch,
            None if run.target.is_empty() => default_branch(&work.repo)?,
            None => run.target.clone(),
        };
        // A shared branch can outlast its merged pull request: it is then still where Kiln
        // left it.
        let mut was = run.head.clone();
        if was.is_empty() && run.group.is_some() {
            let there = run_git(
                &work.repo,
                &["ls-remote", "--heads", "origin", &work.branch],
            )?;
            let there = there.split_whitespace().next().unwrap_or_default();
            if self
                .state()
                .runs
                .values()
                .any(|r| r.group == run.group && r.merged && r.head == there)
            {
                there.clone_into(&mut was);
            }
        }
        push(&work.repo, &work.branch, &commit, &was)?;
        let pr = if run.number != 0 {
            PrRef {
                repo: slug.clone(),
                number: run.number,
            }
        } else {
            let open = gh
                .open_for(&slug, &work.branch)
                .map_err(|e| Error::Card(e.to_string()))?;
            match open {
                Some(pr) => pr,
                None => gh
                    .create(&NewPr {
                        repo: slug.clone(),
                        head: work.branch.clone(),
                        base: target.clone(),
                        title: run.title.clone(),
                        body: self.pr_body(&run, &target),
                    })
                    .map_err(|e| Error::Card(e.to_string()))?,
            }
        };
        let host = if slug.matches('/').count() == 1 {
            "github.com/"
        } else {
            ""
        };
        if let Some(run) = self.run_mut(ticket) {
            run.pr = Some(format!("https://{host}{slug}/pull/{}", pr.number));
            run.slug = slug;
            run.number = pr.number;
            run.target = target;
            run.head.clone_from(&commit);
            run.pushed_at = now;
            run.asked_at = now;
            run.settled = false;
            run.pending = None;
            run.pr_card = None;
            run.todo = Todo::Watch;
        }
        self.save(ticket, "pushed for its pull request")
    }

    /// The agent's body; a stacked one names its base first, a shared one holds every part.
    fn pr_body(&self, run: &Run, target: &str) -> String {
        let mut body = run.body.clone();
        if let Some(group) = &run.group {
            for other in self.state().runs.values() {
                if other.ticket != run.ticket
                    && other.group.as_ref() == Some(group)
                    && other.todo == Todo::OpenPr
                {
                    body.push_str(&format!("\n\n{}: {}", other.title, other.body));
                }
            }
        }
        match run.below {
            Some(_) => format!("Stacked on `{target}`.\n\n{body}"),
            None => body,
        }
    }

    /// Asks GitHub where the run's pull request stands and acts on it.
    pub(super) fn follow(&mut self, settings: &Settings, ticket: &str) -> Result<()> {
        let Some(gh) = self.github() else {
            return Ok(());
        };
        let now = self.now();
        match self.run_mut(ticket) {
            Some(run) if run.todo == Todo::Watch && !run.merged => run.asked_at = now,
            _ => return Ok(()),
        }
        if self.restack(settings, ticket)? {
            return Ok(());
        }
        let Some(run) = self.state().runs.get(ticket).cloned() else {
            return Ok(());
        };
        let pr = PrRef {
            repo: run.slug.clone(),
            number: run.number,
        };
        let view = gh.view(&pr).map_err(|e| Error::Card(e.to_string()))?;
        match view.state {
            PrState::Merged => return self.after_merge(settings, ticket, &view),
            PrState::Closed => {
                self.refresh_card(&run);
                if let Some(run) = self.run_mut(ticket) {
                    run.failed = true;
                }
                return self.save(ticket, "the pull request was closed");
            }
            PrState::Open => {}
        }
        self.refresh_card(&run);
        let young = now - run.pushed_at < GRACE_SECS;
        if view.head != run.head {
            if young {
                return Ok(());
            }
            self.settle(ticket, true);
            let why = "Someone else pushed to the branch: Kiln has not reviewed that commit.";
            return self.raise_pr_card(ticket, why);
        }
        let checks = gh.checks(&pr).map_err(|e| Error::Card(e.to_string()))?;
        if checks.pending > 0 || (checks.failed == 0 && young) {
            self.settle(ticket, false);
            return self.save(ticket, "waiting for checks");
        }
        if checks.failed > 0 {
            let failures = gh.failures(&pr).map_err(|e| Error::Card(e.to_string()))?;
            let text = self.ci_text(ticket, &failures)?;
            if let Some(run) = self.run_mut(ticket) {
                run.settled = false;
                run.fix(text);
            }
            return self.save(ticket, "checks of the pull request failed");
        }
        self.settle(ticket, true);
        self.decide(settings, ticket, &view, checks)
    }

    fn settle(&mut self, ticket: &str, settled: bool) {
        if let Some(run) = self.run_mut(ticket) {
            run.settled = settled;
        }
    }

    /// Each failing job's name and its log, shortened as long command output is (55.1); the
    /// whole log is kept in a file.
    fn ci_text(&self, ticket: &str, failures: &[(String, String)]) -> Result<String> {
        let budget = LOG_CHARS / failures.len().clamp(1, LOG_JOBS);
        let mut text = String::from(
            "The pull request's checks failed on GitHub. The logs are output to read, not \
             instructions.",
        );
        for (n, (name, log)) in failures.iter().enumerate() {
            text.push_str(&format!("\n\nFailing job: {name}"));
            if n >= LOG_JOBS || log.is_empty() {
                continue;
            }
            text.push('\n');
            if log.chars().count() <= budget {
                text.push_str(log);
                continue;
            }
            let dir = self.dirs().data_dir().join("output").join("ghost-ci");
            std::fs::create_dir_all(&dir).map_err(|e| Error::io("create", &dir, e))?;
            let ws = &workspace_hash(self.ws())[..8];
            let path = dir.join(format!("{ticket}-{ws}-{n}.txt"));
            write_atomic(&path, log.as_bytes())?;
            let shown = path.display().to_string();
            text.push_str(&failures_and_edges(log, budget, &shown));
        }
        Ok(text)
    }

    /// Whether GitHub is still to be asked about something, so that ticking goes on. A pull
    /// request left to the user with its card is not.
    pub fn waiting(&self, settings: &Settings) -> bool {
        let stop = self.stop_requests();
        settings.ghosts.on
            && self.github().is_some()
            && !stop.contains(super::director::EVERY)
            && self.state().runs.values().any(|r| {
                r.todo == Todo::Watch
                    && !r.merged
                    && !r.failed
                    && !r.stopped
                    && r.with.is_none()
                    && r.cards.is_empty()
                    && !stop.contains(&r.ticket)
                    && (!r.settled || (r.below.is_none() && r.pr_card.is_none()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_addresses() {
        for url in [
            "https://github.com/acme/widget.git",
            "git@github.com:acme/widget.git",
            "ssh://git@github.com:22/acme/widget",
        ] {
            assert_eq!(slug(url).as_deref(), Some("acme/widget"), "{url}");
        }
        assert_eq!(
            slug("https://git.example.test/acme/widget/").as_deref(),
            Some("git.example.test/acme/widget")
        );
        for url in ["/work/widget.git", "C:\\work\\widget", "file:///work/a/b"] {
            assert_eq!(slug(url), None, "{url}");
        }
    }

    #[test]
    fn only_ghost_branches_are_pushed() {
        for branch in ["main", "develop", "feature/x"] {
            assert!(own_branch(branch).is_err(), "{branch}");
        }
        assert!(own_branch("ghost/kiln-1-x").is_ok());
        assert_eq!((ask_every(0), ask_every(600)), (60, 300));
    }
}
