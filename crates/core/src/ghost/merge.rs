//! When Kiln merges a Ghost's pull request, and what follows: the next one of a stack is moved
//! onto the new base, the Ticket closed, the worktree removed and the branch deleted.

use std::path::{Path, PathBuf};

use time::OffsetDateTime;

use crate::cards::CardStore;
use crate::error::{Error, Result};
use crate::git::worktree::Worktrees;
use crate::github::{Checks, MergeMethod, PrRef, PrState, PrView};
use crate::index::Index;
use crate::pr_card::{self, PrFacts};
use crate::session::{SessionId, workspace_key_of};
use crate::settings::{self, MergeRule, Repo, Settings};
use crate::ticket::{State as TicketState, Ticket, is_agent_ready_with};

use super::director::{Director, read_hook_change};
use super::pr::{PROTECTED, default_branch, fetch_branch, listed, push, run_git, tip};
use super::stage::{Run, Todo};
use super::take;

/// The files of the base branch that may hold the sentence.
const RULE_FILES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];

/// What a project writes to let Kiln merge into `branch`.
pub fn sentence(branch: &str) -> String {
    format!(
        "Kiln Ghosts may merge pull requests into {branch} when CI passes and the review is clean."
    )
}

/// Whether a line of `rules` is exactly the sentence, as text or a list item. A code block only
/// shows it and an HTML comment hides it. Any line indented by four spaces or a tab is taken as
/// code.
pub fn allows(rules: &str, branch: &str) -> bool {
    let wanted = sentence(branch);
    let (mut code, mut comment) = (false, false);
    rules.lines().any(|line| {
        let indented = line.starts_with("    ") || line.starts_with('\t');
        let line = line.trim();
        let hidden = comment;
        if !hidden && (line.starts_with("```") || line.starts_with("~~~")) {
            code = !code;
        }
        if !code {
            let mut rest = line;
            loop {
                let mark = if comment { "-->" } else { "<!--" };
                let Some((_, after)) = rest.split_once(mark) else {
                    break;
                };
                (rest, comment) = (after, !comment);
            }
        }
        let line = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line);
        !code && !hidden && !indented && line == wanted
    })
}

/// What [`verdict`] decides from, for a pull request whose checks have all ended without a
/// failure.
#[derive(Debug, Clone, Copy)]
pub struct MergeFacts {
    /// The repository's setting is **Merge when CI passes and the review is clean**.
    pub when_green: bool,
    pub allowed: bool,
    pub checks: Checks,
    /// Still the base Kiln opened it against.
    pub same_base: bool,
    pub mergeable: Option<bool>,
    /// The base is unprotected, or its rules hold the sentence.
    pub rules_allow: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Merge,
    /// GitHub does not know yet whether it can be merged.
    Wait,
    /// The user decides.
    Ask(&'static str),
}

pub fn verdict(f: MergeFacts) -> Verdict {
    if f.checks.passed == 0 {
        Verdict::Ask("No check passed on it: Kiln never merges without one.")
    } else if f.checks.failed + f.checks.pending > 0 {
        Verdict::Wait
    } else if !f.when_green {
        Verdict::Ask("Checks passed and the review is clean.")
    } else if !f.allowed {
        Verdict::Ask("The Ticket is no longer allowed for Ghosts.")
    } else if !f.same_base {
        Verdict::Ask("The base branch of the pull request was changed.")
    } else if !f.rules_allow {
        Verdict::Ask("The project's rules on the base branch do not let Kiln merge into it.")
    } else {
        match f.mergeable {
            Some(true) => Verdict::Merge,
            Some(false) => Verdict::Ask("GitHub says it cannot be merged."),
            None => Verdict::Wait,
        }
    }
}

pub(super) fn repo_of(settings: &Settings, run: &Run) -> Repo {
    settings
        .repos
        .iter()
        .find(|r| r.path == run.repo)
        .cloned()
        .unwrap_or_default()
}

/// What Settings says about the sentence for one repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Kiln may merge into this base branch without it.
    NotNeeded,
    OnBase,
    /// The user's checkout has it, the base branch does not.
    OnlyHere,
    Missing,
}

/// The default branch of `repo`'s remote and whether it has the sentence. Fetches: call it off
/// the UI thread.
pub fn rule_on_base(repo: &Path) -> Result<(String, Rule)> {
    let base = default_branch(repo)?;
    if !PROTECTED.contains(&base.as_str()) {
        return Ok((base, Rule::NotNeeded));
    }
    let commit = fetch_branch(repo, &base)?;
    let on_base = RULE_FILES.iter().any(|file| {
        run_git(
            repo,
            &["--no-replace-objects", "show", &format!("{commit}:{file}")],
        )
        .is_ok_and(|text| allows(&text, &base))
    });
    let here = || {
        RULE_FILES.iter().any(|file| {
            std::fs::read_to_string(repo.join(file)).is_ok_and(|text| allows(&text, &base))
        })
    };
    let rule = match () {
        () if on_base => Rule::OnBase,
        () if here() => Rule::OnlyHere,
        () => Rule::Missing,
    };
    Ok((base, rule))
}

/// Writes the sentence for `base` into the rule file of the checkout at `repo`: `CLAUDE.md`, or
/// `AGENTS.md` where only that exists. Committing it is the user's.
pub fn add_rule(repo: &Path, base: &str) -> Result<PathBuf> {
    let path = RULE_FILES
        .iter()
        .map(|file| repo.join(file))
        .find(|path| path.exists())
        .unwrap_or_else(|| repo.join(RULE_FILES[0]));
    let mut text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Error::io("read", &path, e)),
    };
    if allows(&text, base) {
        return Ok(path);
    }
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push_str(end);
        }
        text.push_str(end);
    }
    text.push_str(&sentence(base));
    text.push_str(end);
    if !allows(&text, base) {
        return Err(Error::Git(format!(
            "{} ends inside a code block or a comment: add the sentence by hand.",
            path.display()
        )));
    }
    std::fs::write(&path, text).map_err(|e| Error::io("write", &path, e))?;
    Ok(path)
}

/// Whether the rules on the remote's `base`, fetched now, let Kiln merge into it.
fn rules_allow(run: &Run, base: &str) -> bool {
    if !PROTECTED.contains(&base) {
        return true;
    }
    fetch_branch(&run.repo, base).is_ok_and(|commit| {
        RULE_FILES.iter().any(|file| {
            run_git(
                &run.repo,
                &["--no-replace-objects", "show", &format!("{commit}:{file}")],
            )
            .is_ok_and(|text| allows(&text, base))
        })
    })
}

impl Director {
    pub(super) fn decide(
        &mut self,
        settings: &Settings,
        ticket: &str,
        view: &PrView,
        checks: Checks,
    ) -> Result<()> {
        let Some(gh) = self.github() else {
            return Ok(());
        };
        let Some(run) = self.state().runs.get(ticket).cloned() else {
            return Ok(());
        };
        if run.below.is_some() {
            return self.save(ticket, "waits for the one below");
        }
        let pr = PrRef {
            repo: run.slug.clone(),
            number: run.number,
        };
        let repo = repo_of(settings, &run);
        let when_green = repo.merge == MergeRule::WhenGreen;
        let mut index = Index::open(self.ws(), self.dirs())?;
        index.sync()?;
        let file = Ticket::read(&index.resolve(ticket)?.path)?;
        let facts = MergeFacts {
            when_green,
            allowed: is_agent_ready_with(self.dirs(), self.ws(), &file, &settings.repos),
            checks,
            same_base: view.base == run.target,
            mergeable: if when_green {
                gh.mergeable(&pr).map_err(|e| Error::Card(e.to_string()))?
            } else {
                None
            },
            rules_allow: when_green && rules_allow(&run, &view.base),
        };
        match verdict(facts) {
            Verdict::Wait => self.save(ticket, "waits for GitHub"),
            Verdict::Ask(why) => self.raise_pr_card(ticket, why),
            Verdict::Merge => {
                let method = match repo.method {
                    settings::MergeMethod::Squash => MergeMethod::Squash,
                    _ => MergeMethod::Merge,
                };
                if let Err(e) = gh.merge(&pr, method, &run.head) {
                    return self.raise_pr_card(ticket, &format!("Kiln could not merge it: {e}"));
                }
                match gh.view(&pr) {
                    Ok(now) if now.state == PrState::Merged => {
                        self.after_merge(settings, ticket, &now)
                    }
                    _ => self.save(ticket, "asked GitHub to merge"),
                }
            }
        }
    }

    /// Raises the run's pull request card, or brings it up to date. Upper ones of a stack get
    /// none until they are at the bottom.
    pub(super) fn raise_pr_card(&mut self, ticket: &str, why: &str) -> Result<()> {
        let Some(gh) = self.github() else {
            return Ok(());
        };
        let Some(run) = self.state().runs.get(ticket).cloned() else {
            return Ok(());
        };
        if run.below.is_some() || run.pr_card.is_some() {
            return Ok(());
        }
        let shown = PrFacts {
            repo: run.slug.clone(),
            number: run.number,
            title: run.title.clone(),
            base: run.target.clone(),
            head: run.head.clone(),
            ..PrFacts::default()
        };
        let (_, facts) =
            pr_card::fetch(gh.as_ref(), &shown).map_err(|e| Error::Card(e.to_string()))?;
        let session = run
            .session
            .as_deref()
            .and_then(|s| SessionId::parse(s).ok());
        let id = pr_card::raise(
            &CardStore::new(self.dirs().cards_file()),
            &workspace_key_of(self.ws()),
            &facts,
            (session, ticket),
            why,
        )?;
        if let Some(run) = self.run_mut(ticket) {
            run.pr_card = Some(id);
        }
        self.save(ticket, why)
    }

    /// Brings the run's open card up to date; one that cannot be is left as it is.
    pub(super) fn refresh_card(&self, run: &Run) {
        if let (Some(id), Some(gh)) = (&run.pr_card, self.github()) {
            let store = CardStore::new(self.dirs().cards_file());
            let _ = pr_card::refresh(&store, id, gh.as_ref());
        }
    }

    /// Once the run below is merged: points the pull request at that one's base and brings the
    /// branch onto it, so that its checks run again. `true` when there was something to do.
    pub(super) fn restack(&mut self, settings: &Settings, ticket: &str) -> Result<bool> {
        let Some(run) = self.state().runs.get(ticket).cloned() else {
            return Ok(false);
        };
        let Some(lower) = run.below.as_ref().and_then(|b| self.state().runs.get(b)) else {
            return Ok(false);
        };
        if !lower.merged {
            return Ok(false);
        }
        let target = lower.target.clone();
        let Some(gh) = self.github() else {
            return Ok(false);
        };
        if run.number != 0 {
            let pr = PrRef {
                repo: run.slug.clone(),
                number: run.number,
            };
            gh.edit_base(&pr, &target)
                .map_err(|e| Error::Card(e.to_string()))?;
        }
        let work = listed(self, &run)?;
        let was = tip(&work)?;
        let base = fetch_branch(&work.repo, &target)?;
        let onto = format!("refs/remotes/origin/{target}");
        let squash = repo_of(settings, &run).method == settings::MergeMethod::Squash;
        let there = run_git(&work.path, &["merge-base", "--is-ancestor", &onto, "HEAD"]).is_ok();
        let moved = if there {
            Ok(String::new())
        } else if squash {
            run_git(&work.path, &["rebase", "--onto", &onto, &run.base])
        } else {
            run_git(&work.path, &["merge", "--no-edit", &onto])
        };
        let conflict = moved.is_err();
        if conflict {
            let undo = if squash { "rebase" } else { "merge" };
            let _ = run_git(&work.path, &[undo, "--abort"]);
        }
        let commit = tip(&work)?;
        let now = self.now();
        let unseen = !conflict && run.number != 0 && was != run.head;
        let pushes = !conflict && !unseen && run.number != 0;
        if pushes {
            push(&work.repo, &work.branch, &commit, &run.head)?;
        }
        let unmerged = Worktrees::new(self.dirs())
            .list()?
            .into_iter()
            .find(|w| w.branch == target && w.repo == work.repo);
        let start = unmerged
            .as_ref()
            .map_or(&base, |w| w.start.as_ref().unwrap_or(&w.base))
            .clone();
        let below = unmerged.and_then(|w| {
            self.state()
                .runs
                .values()
                .filter(|r| r.worktree == w.path && r.ticket != ticket && !r.merged)
                .min_by_key(|r| r.with.is_some())
                .map(|r| r.ticket.clone())
        });
        if let Some(run) = self.run_mut(ticket) {
            let own = std::mem::replace(&mut run.base, base);
            run.below = below;
            run.target.clone_from(&target);
            run.settled = false;
            if conflict {
                let how = if squash {
                    format!("`git rebase --onto origin/{target} {own}`")
                } else {
                    format!("`git merge origin/{target}`")
                };
                run.fix(format!(
                    "The branch below was merged into {target} and this branch conflicts with \
                     it. Run {how}, solve the conflicts and commit."
                ));
            } else if run.reviewed == was {
                run.reviewed.clone_from(&commit);
            }
            if unseen {
                run.todo = Todo::Check;
            }
            if pushes {
                run.head = commit;
                run.pushed_at = now;
                run.asked_at = now;
            }
        }
        self.restart_chain(ticket, &start)?;
        self.save(ticket, "moved onto the new base")?;
        Ok(true)
    }

    fn restart_chain(&mut self, ticket: &str, start: &str) -> Result<()> {
        let dirs = self.dirs().clone();
        let trees = Worktrees::new(&dirs);
        let mut ids = vec![ticket.to_owned()];
        let mut next = 0;
        while let Some(id) = ids.get(next).cloned() {
            let above: Vec<String> = self
                .state()
                .runs
                .values()
                .filter(|r| r.below.as_ref() == Some(&id) && !ids.contains(&r.ticket))
                .map(|r| r.ticket.clone())
                .collect();
            ids.extend(above);
            if let Some(run) = self.run_mut(&id) {
                trees.set_start(&run.worktree, start)?;
                read_hook_change(&dirs, run);
            }
            next += 1;
        }
        Ok(())
    }

    /// The pull request is merged into `base`.
    pub(super) fn after_merge(
        &mut self,
        settings: &Settings,
        ticket: &str,
        view: &PrView,
    ) -> Result<()> {
        let Some(run) = self.state().runs.get(ticket).cloned() else {
            return Ok(());
        };
        self.refresh_card(&run);
        let within = |args: &[&str]| run_git(&run.repo, args).is_ok();
        let known = within(&["cat-file", "-e", &format!("{}^{{commit}}", view.head)]);
        let late: Vec<String> = self
            .state()
            .runs
            .values()
            .filter(|r| {
                r.with.as_deref() == Some(ticket)
                    && r.group.is_some()
                    && !r.reviewed.is_empty()
                    && known
                    && !within(&["merge-base", "--is-ancestor", &r.reviewed, &view.head])
            })
            .map(|r| r.ticket.clone())
            .collect();
        for id in &late {
            if let Some(own) = self.run_mut(id) {
                own.with = None;
                own.todo = Todo::OpenPr;
                own.settled = false;
            }
            self.save(id, "not in what was merged")?;
        }
        if view.base != run.target && run.below.is_some() {
            if let Some(run) = self.run_mut(ticket) {
                run.with = run.below.take();
            }
            return self.save(ticket, "merged into the branch below");
        }
        let all: Vec<String> = std::iter::once(ticket.to_owned())
            .chain(
                self.state()
                    .runs
                    .values()
                    .filter(|r| r.with.as_deref() == Some(ticket))
                    .map(|r| r.ticket.clone()),
            )
            .collect();
        for done in &all {
            if let Some(own) = self.run_mut(done) {
                own.merged = true;
                own.settled = true;
                // What is stacked on any of them moves to where this pull request went.
                own.target.clone_from(&run.target);
            }
        }
        self.save(ticket, "merged")?;
        for done in &all {
            if let Err(e) = self.close_ticket(done, run.pr.as_deref().unwrap_or_default()) {
                self.save(done, &format!("its Ticket stays open: {e}"))?;
            }
        }
        let held = take::held(self.state(), &self.taken);
        let above: Vec<String> = self
            .state()
            .runs
            .values()
            .filter(|r| {
                r.below.as_ref().is_some_and(|b| all.contains(b))
                    && !all.contains(&r.ticket)
                    && r.todo == Todo::Watch
                    // The user's worktree: restacked once given back.
                    && !held.contains(&r.ticket)
            })
            .map(|r| r.ticket.clone())
            .collect();
        for next in above {
            if let Err(e) = self.restack(settings, &next) {
                self.save(&next, &format!("could not move onto the new base: {e}"))?;
            }
        }
        if let Err(e) = self.clean_up(&run) {
            self.save(ticket, &format!("left in place: {e}"))?;
        }
        Ok(())
    }

    fn close_ticket(&self, ticket: &str, address: &str) -> Result<()> {
        let mut index = Index::open(self.ws(), self.dirs())?;
        index.sync()?;
        let path = index.resolve(ticket)?.path;
        let mut file = Ticket::read(&path)?;
        if file.state != TicketState::Done {
            file.state = TicketState::Done;
            file.closed = Some(OffsetDateTime::now_utc());
            file.close_reason = Some(address.to_owned());
            file.save(&path)?;
        }
        Ok(())
    }

    /// Removes the worktree and the remote branch, unless another run or an open pull request
    /// still uses them.
    fn clean_up(&self, run: &Run) -> Result<()> {
        let others = self
            .state()
            .runs
            .values()
            .filter(|r| r.ticket != run.ticket);
        let shared = others
            .chain(self.elsewhere())
            .any(|r| r.worktree == run.worktree && !r.merged && !r.failed);
        if shared {
            return Ok(());
        }
        let work = listed(self, run)?;
        Worktrees::new(self.dirs()).remove(&work.path)?;
        let Some(gh) = self.github() else {
            return Ok(());
        };
        let based = gh
            .based_on(&run.slug, &work.branch)
            .map_err(|e| Error::Card(e.to_string()))?;
        let there = run_git(
            &work.repo,
            &["ls-remote", "--heads", "origin", &work.branch],
        )?;
        if !based && !there.is_empty() {
            push(&work.repo, &work.branch, "", &run.head)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sentence_is_exact() {
        let line = sentence("main");
        assert!(allows(&format!("# Rules\n\n- {line}\n"), "main"));
        assert!(!allows(&line, "develop"));
        assert!(!allows(&format!("Never write: {line}"), "main"));
        assert!(!allows(&format!("```\n{line}\n```"), "main"));
        assert!(!allows(&format!("<!--\n{line}\n-->"), "main"));
        assert!(!allows(&format!("<!-- off\n{line}"), "main"));
        assert!(!allows(&format!("Text\n\n    {line}\n"), "main"));
        assert!(!allows(&format!("\t- {line}"), "main"));
        assert!(allows(&format!("<!-- a note -->\n{line}"), "main"));
        assert!(allows(&format!("```\n<!--\n```\n{line}"), "main"));
    }

    #[test]
    fn every_condition_is_needed() {
        let all = MergeFacts {
            when_green: true,
            allowed: true,
            checks: Checks {
                passed: 1,
                failed: 0,
                pending: 0,
            },
            same_base: true,
            mergeable: Some(true),
            rules_allow: true,
        };
        assert_eq!(verdict(all), Verdict::Merge);
        let off: [fn(&mut MergeFacts); 6] = [
            |f| f.when_green = false,
            |f| f.allowed = false,
            |f| f.checks.passed = 0,
            |f| f.same_base = false,
            |f| f.mergeable = Some(false),
            |f| f.rules_allow = false,
        ];
        for change in off {
            let mut facts = all;
            change(&mut facts);
            assert!(matches!(verdict(facts), Verdict::Ask(_)), "{facts:?}");
        }
        let unknown = MergeFacts {
            mergeable: None,
            ..all
        };
        assert_eq!(verdict(unknown), Verdict::Wait);
    }
}
