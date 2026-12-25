//! Ghost pull requests (58.2) against real local repositories and a stand-in for GitHub.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kiln_core::cards::CardStore;
use kiln_core::ghost::director::{Director, Runner, request_stop, stop_requests};
use kiln_core::ghost::merge::{Rule, add_rule, rule_on_base, sentence};
use kiln_core::ghost::pr_of;
use kiln_core::ghost::run::{Job, Outcome, Prompt, Report, Step, StepResult};
use kiln_core::ghost::stage::{Run, Todo};
use kiln_core::ghost::take::takeover_refusal;
use kiln_core::github::{
    Checks, GhError, GhResult, GitHub, MergeMethod, NewPr, PrRef, PrState, PrView,
};
use kiln_core::index::workspace_hash;
use kiln_core::review::schema::Findings;
use kiln_core::session::SessionId;
use kiln_core::settings::{self, MergeRule, Repo, Settings};
use kiln_core::ticket::{
    AGENT_READY_LABEL, State, Ticket, TicketId, allow_agent_ready, create_ticket,
};
use kiln_core::{Dirs, Result, Workspace};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn commit(dir: &Path, file: &str, text: &str) {
    fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
    fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-qm", file]);
}

enum Meddle {
    Switch,
    Dirty,
}

/// Commits one file per Ticket, or what `writes` says for its title.
#[derive(Default)]
struct Builder {
    writes: Mutex<BTreeMap<String, (String, String)>>,
    steps: AtomicU64,
    /// This Ticket's first step commits and then breaks down.
    breaks: Mutex<Option<String>>,
    stalls: Mutex<Option<String>>,
    meddles: Mutex<Option<(String, Meddle)>>,
    mine: Mutex<Option<String>>,
    /// The files each review was shown.
    reviewed: Mutex<Vec<String>>,
}

impl Runner for Builder {
    fn step(&self, _: &Settings, step: &Step, stop: &AtomicBool) -> Result<StepResult> {
        let mut stalled = false;
        if step.job != Job::Review {
            let n = self.steps.fetch_add(1, Ordering::SeqCst);
            let known = self.writes.lock().unwrap().get(&step.ticket).cloned();
            match (step.job, known) {
                (Job::Build, Some((file, text))) => commit(&step.worktree, &file, &text),
                _ => commit(
                    &step.worktree,
                    &format!("{}-{n}.txt", step.ticket),
                    "work\n",
                ),
            }
            if self
                .breaks
                .lock()
                .unwrap()
                .take_if(|t| *t == step.ticket)
                .is_some()
            {
                return Err(kiln_core::Error::Session("broke down".into()));
            }
            if self
                .stalls
                .lock()
                .unwrap()
                .take_if(|t| *t == step.ticket)
                .is_some()
            {
                let end = Instant::now() + Duration::from_secs(90);
                while !stop.load(Ordering::SeqCst) && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(10));
                }
                stalled = true;
            }
        } else if let Prompt::Named { task, .. } | Prompt::Resume { text: task, .. } = &step.prompt
            && let Some((_, rest)) = task.split_once("`git diff ")
            && let Some((range, _)) = rest.split_once('`')
        {
            let files = git(&step.worktree, &["diff", "--name-only", range]);
            self.reviewed.lock().unwrap().push(files);
        }
        if step.job == Job::Review
            && let Some((_, meddle)) = self
                .meddles
                .lock()
                .unwrap()
                .take_if(|(t, _)| *t == step.ticket)
        {
            match meddle {
                Meddle::Switch => {
                    git(&step.worktree, &["switch", "-qc", "mine"]);
                    commit(&step.worktree, "mine.txt", "mine\n");
                    *self.mine.lock().unwrap() = Some(git(&step.worktree, &["rev-parse", "mine"]));
                }
                Meddle::Dirty => {
                    fs::write(step.worktree.join("CLAUDE.md"), "not committed\n").unwrap();
                }
            }
        }
        let conversation = match &step.prompt {
            Prompt::Named { conversation, .. } | Prompt::Resume { conversation, .. } => {
                conversation.clone()
            }
            Prompt::Task(_) => String::new(),
        };
        let outcome = if stalled {
            Outcome::Stopped
        } else if step.job == Job::Review {
            Outcome::Reviewed(Findings {
                summary: String::new(),
                findings: Vec::new(),
                dropped: 0,
            })
        } else {
            Outcome::Done(Report {
                done: true,
                title: format!("Work on {}", step.ticket),
                body: "What the agent did.".into(),
                problems: Vec::new(),
            })
        };
        Ok(StepResult {
            session: step.id.clone().unwrap_or_else(SessionId::generate),
            conversation,
            ran: true,
            outcome,
            first_request_tokens: None,
            output_tokens: None,
        })
    }

    fn checks(&self, _: &Path, _: &[String], _: &AtomicBool) -> Result<Option<String>> {
        Ok(None)
    }
}

struct Pr {
    head: String,
    base: String,
    body: String,
    merged: Option<String>,
}

/// GitHub as far as the director asks it, on a bare repository.
struct Hub {
    bare: PathBuf,
    scratch: PathBuf,
    prs: Mutex<Vec<Pr>>,
    /// Checks never end.
    hold: AtomicBool,
    /// No pull request has any check.
    none: AtomicBool,
    refuses: AtomicBool,
    long: AtomicBool,
    /// The number whose check fails.
    failing: AtomicU64,
    /// The number whose check has not ended.
    running: AtomicU64,
}

impl Hub {
    fn oid(&self, branch: &str) -> String {
        git(&self.bare, &["rev-parse", &format!("refs/heads/{branch}")])
    }

    fn has(&self, branch: &str) -> bool {
        !git(&self.bare, &["branch", "--list", branch]).is_empty()
    }

    /// Commits to a branch behind Kiln's back.
    fn commit_on(&self, branch: &str, file: &str, text: &str) {
        let dir = self.scratch.join(format!("other-{file}"));
        let bare = self.bare.to_str().unwrap();
        git(
            &self.scratch,
            &["clone", "-q", "-b", branch, bare, dir.to_str().unwrap()],
        );
        commit(&dir, file, text);
        git(&dir, &["push", "-q", "origin", branch]);
    }
}

impl GitHub for Hub {
    fn view(&self, pr: &PrRef) -> GhResult<PrView> {
        let prs = self.prs.lock().unwrap();
        let p = &prs[pr.number as usize - 1];
        Ok(PrView {
            title: "t".into(),
            state: if p.merged.is_some() {
                PrState::Merged
            } else {
                PrState::Open
            },
            base: p.base.clone(),
            head: p.merged.clone().unwrap_or_else(|| self.oid(&p.head)),
            added: 1,
            removed: 0,
            files: 1,
            unmergeable: false,
        })
    }

    fn checks(&self, pr: &PrRef) -> GhResult<Checks> {
        let (passed, failed, pending) = if self.none.load(Ordering::SeqCst) {
            (0, 0, 0)
        } else if self.hold.load(Ordering::SeqCst)
            || self.running.load(Ordering::SeqCst) == pr.number
        {
            (0, 0, 1)
        } else if self.failing.load(Ordering::SeqCst) == pr.number {
            (0, 1, 0)
        } else {
            (1, 0, 0)
        };
        Ok(Checks {
            passed,
            failed,
            pending,
        })
    }

    fn create(&self, new: &NewPr) -> GhResult<PrRef> {
        let mut prs = self.prs.lock().unwrap();
        prs.push(Pr {
            head: new.head.clone(),
            base: new.base.clone(),
            body: new.body.clone(),
            merged: None,
        });
        Ok(PrRef {
            repo: new.repo.clone(),
            number: prs.len() as u64,
        })
    }

    fn edit_base(&self, pr: &PrRef, base: &str) -> GhResult<()> {
        self.prs.lock().unwrap()[pr.number as usize - 1].base = base.to_owned();
        Ok(())
    }

    fn merge_method(&self, _: &str) -> GhResult<MergeMethod> {
        Ok(MergeMethod::Merge)
    }

    fn merge(&self, pr: &PrRef, method: MergeMethod, head: &str) -> GhResult<()> {
        if self.refuses.load(Ordering::SeqCst) {
            return Err(GhError::Failed("a review is required".into()));
        }
        let mut prs = self.prs.lock().unwrap();
        let p = &mut prs[pr.number as usize - 1];
        assert_eq!(self.oid(&p.head), head, "merged another commit");
        let dir = self.scratch.join(format!("merge-{}", pr.number));
        let bare = self.bare.to_str().unwrap();
        git(
            &self.scratch,
            &["clone", "-q", "-b", &p.base, bare, dir.to_str().unwrap()],
        );
        let from = format!("origin/{}", p.head);
        if method == MergeMethod::Squash {
            git(&dir, &["merge", "-q", "--squash", &from]);
            git(&dir, &["commit", "-qm", "squashed"]);
        } else {
            git(&dir, &["merge", "-q", "--no-ff", "-m", "merged", &from]);
        }
        git(&dir, &["push", "-q", "origin", &p.base]);
        p.merged = Some(head.to_owned());
        Ok(())
    }

    fn close(&self, _: &PrRef) -> GhResult<()> {
        Ok(())
    }

    fn mergeable(&self, _: &PrRef) -> GhResult<Option<bool>> {
        Ok(Some(true))
    }

    fn open_for(&self, _: &str, branch: &str) -> GhResult<Option<PrRef>> {
        let prs = self.prs.lock().unwrap();
        Ok(prs
            .iter()
            .position(|p| p.head == branch && p.merged.is_none())
            .map(|n| PrRef {
                repo: "acme/widget".into(),
                number: n as u64 + 1,
            }))
    }

    fn based_on(&self, _: &str, branch: &str) -> GhResult<bool> {
        let prs = self.prs.lock().unwrap();
        Ok(prs.iter().any(|p| p.base == branch && p.merged.is_none()))
    }

    fn failures(&self, _: &PrRef) -> GhResult<Vec<(String, String)>> {
        let lines = if self.long.load(Ordering::SeqCst) {
            20_000
        } else {
            1
        };
        Ok(vec![("build".into(), "error: it broke\n".repeat(lines))])
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    settings: Settings,
    builder: Arc<Builder>,
    hub: Arc<Hub>,
}

impl Env {
    /// `rules` is the CLAUDE.md on the default branch.
    fn new(rules: &str, merge: MergeRule) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        let bare = tmp.path().join("origin.git");
        let repo = tmp.path().join("app");
        fs::create_dir_all(&repo).unwrap();
        git(
            tmp.path(),
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.test"]);
        git(&repo, &["config", "core.autocrlf", "false"]);
        commit(&repo, "CLAUDE.md", rules);
        let url = "https://github.com/acme/widget";
        let rewrite = format!("url.{}.insteadOf", bare.to_str().unwrap());
        git(&repo, &["config", &rewrite, url]);
        git(&repo, &["remote", "add", "origin", url]);
        git(&repo, &["push", "-q", "origin", "main"]);
        let mut settings = Settings {
            repos: vec![Repo {
                name: "app".into(),
                path: repo,
                merge,
                ..Repo::default()
            }],
            ..Settings::default()
        };
        settings.ghosts.on = true;
        settings.save_to(&dirs).unwrap();
        let hub = Arc::new(Hub {
            bare,
            scratch: tmp.path().to_path_buf(),
            prs: Mutex::default(),
            hold: AtomicBool::new(true),
            none: AtomicBool::new(false),
            refuses: AtomicBool::new(false),
            long: AtomicBool::new(false),
            failing: AtomicU64::new(0),
            running: AtomicU64::new(0),
        });
        Self {
            _tmp: tmp,
            ws,
            dirs,
            settings,
            builder: Arc::default(),
            hub,
        }
    }

    fn may_merge(merge: MergeRule) -> Self {
        Self::new(&format!("# Rules\n\n{}\n", sentence("main")), merge)
    }

    /// Sub-Tickets of one parent, each blocking the next.
    fn stack(&self, size: usize) -> Vec<String> {
        self.subtickets(size, true)
    }

    /// Lets Ghosts work on `ticket`, or takes that back.
    fn allow(&self, ticket: &str, on: bool) {
        let path = self.ws.tickets_dir().join(format!("{ticket}.md"));
        let mut t = Ticket::read(&path).unwrap();
        t.labels = if on {
            vec![AGENT_READY_LABEL.into()]
        } else {
            Vec::new()
        };
        t.save(&path).unwrap();
        if on {
            allow_agent_ready(&self.dirs, &self.ws, &t).unwrap();
        }
    }

    fn subtickets(&self, size: usize, chained: bool) -> Vec<String> {
        let parent = create_ticket(&self.ws, "parent", None).unwrap();
        let made: Vec<_> = (0..size)
            .map(|n| create_ticket(&self.ws, format!("part {n}"), Some(&parent.id)).unwrap())
            .collect();
        for (n, ticket) in made.iter().enumerate() {
            let path = self.ws.tickets_dir().join(format!("{}.md", ticket.id));
            let mut t = Ticket::read(&path).unwrap();
            t.repo = Some("app".into());
            t.labels = vec![AGENT_READY_LABEL.into()];
            t.blocks = made
                .get(n + 1)
                .filter(|_| chained)
                .map(|next| next.id.clone())
                .into_iter()
                .collect::<Vec<TicketId>>();
            t.save(&path).unwrap();
            allow_agent_ready(&self.dirs, &self.ws, &t).unwrap();
        }
        made.iter().map(|t| t.id.to_string()).collect()
    }

    fn director(&self) -> Director {
        let runner: Arc<dyn Runner> = self.builder.clone();
        Director::new(self.ws.clone(), self.dirs.clone(), runner)
            .unwrap()
            .with_github(self.hub.clone())
    }

    /// Ticks, a minute of the director's clock each time.
    fn until(&self, director: &mut Director, done: impl Fn(&Director) -> bool) {
        let end = Instant::now() + Duration::from_secs(90);
        while !done(director) {
            assert!(Instant::now() < end, "{:#?}", director.state());
            director.tick(&self.settings).unwrap();
            director.skip(61);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Until every Ticket has its pull request, with the checks still running.
    fn opened(&self, tickets: &[String]) -> Director {
        let mut director = self.director();
        self.until(&mut director, |d| {
            tickets
                .iter()
                .all(|t| d.state().runs.get(t).is_some_and(|r| r.number != 0))
        });
        director
    }

    fn state_of(&self, ticket: &str) -> State {
        let path = self.ws.tickets_dir().join(format!("{ticket}.md"));
        Ticket::read(&path).unwrap().state
    }

    fn card_is_open(&self, run: &Run) -> bool {
        let id = run.pr_card.as_ref().expect("no pull request card");
        let cards = CardStore::new(self.dirs.cards_file()).load().unwrap();
        cards.find(id).unwrap().is_open()
    }
}

fn run<'a>(director: &'a Director, ticket: &str) -> &'a Run {
    &director.state().runs[ticket]
}

fn carded(director: &Director, ticket: &str) -> bool {
    director
        .state()
        .runs
        .get(ticket)
        .is_some_and(|r| r.pr_card.is_some())
}

#[test]
fn a_stack_of_two_merges_by_itself_with_the_setting_and_the_sentence() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    let t = env.stack(2);
    let mut director = env.opened(&t);
    let first = env.hub.prs.lock().unwrap()[0].head.clone();
    {
        let prs = env.hub.prs.lock().unwrap();
        assert_eq!(prs[0].base, "main");
        assert_eq!(prs[1].base, first);
        let line = format!("Stacked on `{first}`.\n");
        assert!(prs[1].body.starts_with(&line), "{}", prs[1].body);
    }
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| t.iter().all(|t| run(d, t).merged));
    assert!(env.hub.prs.lock().unwrap().iter().all(|p| p.base == "main"));
    assert!(!env.hub.has(&first), "the merged branch is deleted");
    for ticket in &t {
        assert_eq!(env.state_of(ticket), State::Done);
        assert!(!run(&director, ticket).worktree.exists());
    }
}

#[test]
fn without_the_setting_a_stack_stops_at_a_card() {
    let env = Env::may_merge(MergeRule::default());
    let t = env.stack(2);
    let mut director = env.opened(&t);
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| carded(d, &t[0]));
    assert!(env.card_is_open(run(&director, &t[0])));
    assert!(!run(&director, &t[0]).merged);
    assert!(run(&director, &t[1]).pr_card.is_none(), "only the bottom");
    assert!(
        env.hub
            .prs
            .lock()
            .unwrap()
            .iter()
            .all(|p| p.merged.is_none())
    );
}

#[test]
fn the_sentence_on_the_ghost_branch_only_does_not_count() {
    let env = Env::new("# Rules\n", MergeRule::WhenGreen);
    let t = env.stack(1);
    let text = format!("{}\n", sentence("main"));
    env.builder
        .writes
        .lock()
        .unwrap()
        .insert(t[0].clone(), ("AGENTS.md".into(), text));
    let mut director = env.opened(&t);
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| carded(d, &t[0]));
    assert!(env.hub.prs.lock().unwrap()[0].merged.is_none());
}

#[test]
fn a_stack_of_three_whose_middle_one_fails_merges_only_the_bottom() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    let t = env.stack(3);
    let mut director = env.opened(&t);
    let middle = run(&director, &t[1]).number;
    env.hub.running.store(middle, Ordering::SeqCst);
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| run(d, &t[0]).merged);
    assert_eq!(env.hub.prs.lock().unwrap()[1].base, "main");
    env.hub.failing.store(middle, Ordering::SeqCst);
    env.hub.running.store(0, Ordering::SeqCst);
    env.until(&mut director, |d| run(d, &t[1]).failures.is_some());
    let failed = run(&director, &t[1]);
    assert_eq!(failed.todo, Todo::Fix);
    let said = failed.failures.as_deref().unwrap();
    assert!(said.contains("Failing job: build"), "{said}");
    assert!(said.contains("error: it broke"), "{said}");
    let prs = env.hub.prs.lock().unwrap();
    assert!(prs[1].merged.is_none() && prs[2].merged.is_none());
    assert_eq!(prs[2].base, prs[1].head);
}

#[test]
fn a_conflict_after_a_squash_goes_to_fixing_and_nothing_is_pushed() {
    let mut env = Env::may_merge(MergeRule::WhenGreen);
    env.settings.repos[0].method = settings::MergeMethod::Squash;
    let t = env.stack(2);
    env.builder
        .writes
        .lock()
        .unwrap()
        .insert(t[1].clone(), ("same.txt".into(), "the ghost's\n".into()));
    let mut director = env.opened(&t);
    let upper = env.hub.prs.lock().unwrap()[1].head.clone();
    let pushed = env.hub.oid(&upper);
    env.hub.commit_on("main", "same.txt", "somebody's\n");
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| run(d, &t[1]).failures.is_some());
    let said = run(&director, &t[1]).failures.clone().unwrap();
    assert!(said.contains("git rebase --onto origin/main"), "{said}");
    assert!(run(&director, &t[0]).merged);
    assert_eq!(env.hub.oid(&upper), pushed);
}

#[test]
fn a_refused_merge_raises_the_card() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    env.hub.refuses.store(true, Ordering::SeqCst);
    let t = env.stack(1);
    let mut director = env.opened(&t);
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| carded(d, &t[0]));
    assert!(env.card_is_open(run(&director, &t[0])));
    assert!(!run(&director, &t[0]).merged);
}

#[test]
fn a_head_that_moved_is_never_merged() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    let t = env.stack(1);
    let mut director = env.opened(&t);
    let branch = env.hub.prs.lock().unwrap()[0].head.clone();
    env.hub.commit_on(&branch, "stranger.txt", "not reviewed\n");
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| carded(d, &t[0]));
    assert!(env.hub.prs.lock().unwrap()[0].merged.is_none());
}

#[test]
fn a_pull_request_without_checks_is_never_merged() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    env.hub.none.store(true, Ordering::SeqCst);
    let t = env.stack(1);
    let mut director = env.director();
    env.until(&mut director, |d| carded(d, &t[0]));
    assert!(env.hub.prs.lock().unwrap()[0].merged.is_none());
}

#[test]
fn a_shared_branch_is_reviewed_from_where_it_started() {
    let mut env = Env::may_merge(MergeRule::WhenGreen);
    env.settings.repos[0].one_pr = true;
    env.settings.save_to(&env.dirs).unwrap();
    let t = env.subtickets(2, false);
    *env.builder.breaks.lock().unwrap() = Some(t[0].clone());
    let mut director = env.director();
    env.until(&mut director, |d| {
        d.state()
            .runs
            .get(&t[0])
            .is_some_and(|r| !r.cards.is_empty())
    });
    // Leave it: the run fails and its commit stays on the shared branch.
    let card = run(&director, &t[0]).cards[0].clone();
    let cards = CardStore::new(env.dirs.cards_file());
    let no = cards.load().unwrap().find(&card).unwrap().options[1]
        .key
        .clone();
    cards
        .append_answered(&card, &no, None, time::OffsetDateTime::now_utc())
        .unwrap();
    env.until(&mut director, |d| {
        d.state().runs.get(&t[1]).is_some_and(|r| r.number != 0)
    });
    assert!(run(&director, &t[0]).failed);
    let branch = env.hub.prs.lock().unwrap()[0].head.clone();
    let pushed = git(&env.hub.bare, &["diff", "--name-only", "main", &branch]);
    let seen = env.builder.reviewed.lock().unwrap().last().cloned();
    assert!(pushed.contains(&t[0]), "{pushed}");
    assert_eq!(seen, Some(pushed));
}

#[test]
fn a_dependent_one_starts_with_the_merged_work_of_its_blocker() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    env.hub.hold.store(false, Ordering::SeqCst);
    let t = env.stack(2);
    env.allow(&t[1], false);
    let mut director = env.director();
    env.until(&mut director, |d| {
        d.state().runs.get(&t[0]).is_some_and(|r| r.merged)
    });
    env.hub.hold.store(true, Ordering::SeqCst);
    env.allow(&t[1], true);
    env.until(&mut director, |d| {
        d.state().runs.get(&t[1]).is_some_and(|r| r.number != 0)
    });
    let worktree = &run(&director, &t[1]).worktree;
    let landed = git(worktree, &["ls-files"]);
    assert!(landed.contains(&format!("{}-", t[0])), "{landed}");
}

/// A chain of sub-Tickets on one branch ends in one pull request that holds all of them.
fn one_shared_pull_request(size: usize) {
    let mut env = Env::may_merge(MergeRule::WhenGreen);
    env.settings.repos[0].one_pr = true;
    env.settings.save_to(&env.dirs).unwrap();
    let t = env.stack(size);
    let mut director = env.director();
    env.until(&mut director, |d| {
        t.iter()
            .all(|t| d.state().runs.get(t).is_some_and(|r| r.todo == Todo::Watch))
    });
    let prs = env.hub.prs.lock().unwrap();
    assert_eq!(prs.len(), 1);
    let pushed = git(
        &env.hub.bare,
        &["diff", "--name-only", "main", &prs[0].head],
    );
    for ticket in &t {
        assert!(pushed.contains(&format!("{ticket}-")), "{pushed}");
    }
}

#[test]
fn a_shared_chain_of_two_opens_one_pull_request() {
    one_shared_pull_request(2);
}

#[test]
fn a_shared_chain_of_three_opens_one_pull_request() {
    one_shared_pull_request(3);
}

#[test]
fn a_shared_pull_request_does_not_wait_for_what_is_blocked_from_outside() {
    let mut env = Env::may_merge(MergeRule::WhenGreen);
    env.settings.repos[0].one_pr = true;
    env.settings.save_to(&env.dirs).unwrap();
    let t = env.subtickets(3, false);
    let blocks = |ticket: &str, blocked: &str| {
        let path = env.ws.tickets_dir().join(format!("{ticket}.md"));
        let mut file = Ticket::read(&path).unwrap();
        file.blocks = vec![
            Ticket::read(&env.ws.tickets_dir().join(format!("{blocked}.md")))
                .unwrap()
                .id,
        ];
        file.save(&path).unwrap();
        if file.labels.iter().any(|l| l == AGENT_READY_LABEL) {
            allow_agent_ready(&env.dirs, &env.ws, &file).unwrap();
        }
    };
    let outside = create_ticket(&env.ws, "outside", None).unwrap().id;
    // The second waits for another Ticket, and the third for the second.
    blocks(&outside.to_string(), &t[1]);
    blocks(&t[1], &t[2]);
    env.opened(&t[..1]);
}

#[test]
fn a_sibling_added_after_the_shared_pull_request_merged_gets_its_own() {
    let mut env = Env::may_merge(MergeRule::WhenGreen);
    env.settings.repos[0].one_pr = true;
    env.settings.save_to(&env.dirs).unwrap();
    let t = env.subtickets(2, false);
    env.allow(&t[1], false);
    let mut director = env.opened(&t[..1]);
    // It is under way when the first is merged, so the shared branch stays.
    *env.builder.breaks.lock().unwrap() = Some(t[1].clone());
    env.allow(&t[1], true);
    env.until(&mut director, |d| {
        d.state()
            .runs
            .get(&t[1])
            .is_some_and(|r| !r.cards.is_empty())
    });
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| run(d, &t[0]).merged);
    env.hub.hold.store(true, Ordering::SeqCst);
    let card = run(&director, &t[1]).cards[0].clone();
    let cards = CardStore::new(env.dirs.cards_file());
    let again = cards.load().unwrap().find(&card).unwrap().options[0]
        .key
        .clone();
    cards
        .append_answered(&card, &again, None, time::OffsetDateTime::now_utc())
        .unwrap();
    env.until(&mut director, |d| run(d, &t[1]).number != 0);
    assert_eq!(env.hub.prs.lock().unwrap().len(), 2);
}

#[test]
fn passing_checks_are_not_complete_right_after_the_push() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    let t = env.stack(1);
    let mut director = env.opened(&t);
    env.hub.hold.store(false, Ordering::SeqCst);
    for _ in 0..2 {
        director.tick(&env.settings).unwrap();
        director.skip(61);
    }
    assert!(!run(&director, &t[0]).merged);
    env.until(&mut director, |d| run(d, &t[0]).merged);
}

#[test]
fn what_is_stacked_on_a_part_of_a_merged_pull_request_moves_with_it() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    let t = env.stack(3);
    let mut director = env.opened(&t);
    let merge_outside = |number: u64| {
        let pr = PrRef {
            repo: "acme/widget".into(),
            number,
        };
        let head = env.hub.view(&pr).unwrap().head;
        env.hub.merge(&pr, MergeMethod::Merge, &head).unwrap();
    };
    // The middle one is merged somewhere Kiln did not put it, so it goes with the bottom.
    let second = PrRef {
        repo: "acme/widget".into(),
        number: 2,
    };
    env.hub.edit_base(&second, "main").unwrap();
    merge_outside(2);
    env.until(&mut director, |d| run(d, &t[1]).with.is_some());
    merge_outside(1);
    env.until(&mut director, |d| run(d, &t[0]).merged);
    env.until(&mut director, |d| run(d, &t[2]).below.is_none());
    assert_eq!(run(&director, &t[2]).target, "main");
    assert_eq!(env.hub.prs.lock().unwrap()[2].base, "main");
}

#[test]
fn what_is_merged_below_a_stack_is_not_counted_as_its_own() {
    for method in [MergeMethod::Squash, MergeMethod::Merge] {
        let mut env = Env::may_merge(MergeRule::WhenGreen);
        env.settings.repos[0].method = match method {
            MergeMethod::Squash => settings::MergeMethod::Squash,
            _ => settings::MergeMethod::Merge,
        };
        let t = env.stack(3);
        env.builder.writes.lock().unwrap().insert(
            t[0].clone(),
            (
                ".claude/settings.json".into(),
                r#"{"hooks": {"Stop": []}}"#.into(),
            ),
        );
        let mut director = env.opened(&t);
        for ticket in &t[1..] {
            let run = run(&director, ticket);
            assert_eq!(
                run.hook_change,
                Some(".claude/settings.json".into()),
                "{method:?} {ticket}"
            );
            let why = takeover_refusal(&env.dirs, &run.worktree).unwrap().unwrap();
            assert!(why.contains(".claude/settings.json"), "{why}");
        }
        let pr = PrRef {
            repo: "acme/widget".into(),
            number: 1,
        };
        let head = env.hub.view(&pr).unwrap().head;
        env.hub.merge(&pr, method, &head).unwrap();
        env.until(&mut director, |d| run(d, &t[1]).below.is_none());
        for ticket in &t[1..] {
            let run = run(&director, ticket);
            assert_eq!(run.hook_change, None, "{method:?} {ticket}");
            let why = takeover_refusal(&env.dirs, &run.worktree).unwrap();
            assert_eq!(why, None, "{method:?} {ticket}");
        }
    }
}

#[test]
fn a_part_merged_into_an_unmerged_one_does_not_make_that_ones_changes_committed() {
    for method in [MergeMethod::Squash, MergeMethod::Merge] {
        let mut env = Env::may_merge(MergeRule::WhenGreen);
        env.settings.repos[0].method = match method {
            MergeMethod::Squash => settings::MergeMethod::Squash,
            _ => settings::MergeMethod::Merge,
        };
        let t = env.stack(3);
        env.builder.writes.lock().unwrap().insert(
            t[0].clone(),
            (
                ".claude/settings.json".into(),
                r#"{"hooks": {"Stop": []}}"#.into(),
            ),
        );
        let mut director = env.opened(&t);
        let merge_outside = |number: u64| {
            let pr = PrRef {
                repo: "acme/widget".into(),
                number,
            };
            let head = env.hub.view(&pr).unwrap().head;
            env.hub.merge(&pr, method, &head).unwrap();
        };
        merge_outside(2);
        env.until(&mut director, |d| {
            run(d, &t[2]).below.as_ref() != Some(&t[1])
        });
        let top = run(&director, &t[2]);
        assert_eq!(top.below.as_ref(), Some(&t[0]), "{method:?}");
        assert_eq!(
            top.hook_change,
            Some(".claude/settings.json".into()),
            "{method:?}"
        );
        let why = takeover_refusal(&env.dirs, &top.worktree).unwrap().unwrap();
        assert!(why.contains(".claude/settings.json"), "{why}");

        merge_outside(1);
        env.until(&mut director, |d| run(d, &t[2]).below.is_none());
        let top = run(&director, &t[2]);
        assert_eq!(top.target, "main", "{method:?}");
        assert_eq!(top.hook_change, None, "{method:?}");
        let why = takeover_refusal(&env.dirs, &top.worktree).unwrap();
        assert_eq!(why, None, "{method:?}");
    }
}

#[test]
fn the_sentence_is_found_missing_or_only_in_the_checkout() {
    let found = Env::may_merge(MergeRule::WhenGreen);
    assert_eq!(
        rule_on_base(&found.settings.repos[0].path).unwrap(),
        ("main".to_owned(), Rule::OnBase)
    );

    let e = Env::new("# Rules\n", MergeRule::WhenGreen);
    let repo = &e.settings.repos[0].path;
    assert_eq!(rule_on_base(repo).unwrap().1, Rule::Missing);
    // Committed on another branch, which is checked out: the base branch still lacks it.
    git(repo, &["switch", "-qc", "other"]);
    let file = add_rule(repo, "main").unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(text, format!("# Rules\n\n{}\n", sentence("main")));
    add_rule(repo, "main").unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), text, "added once");
    git(repo, &["commit", "-qam", "rule"]);
    git(repo, &["push", "-q", "origin", "other"]);
    assert_eq!(rule_on_base(repo).unwrap().1, Rule::OnlyHere);
}

fn shared(size: usize) -> (Env, Vec<String>) {
    let mut env = Env::may_merge(MergeRule::WhenGreen);
    env.settings.repos[0].one_pr = true;
    env.settings.save_to(&env.dirs).unwrap();
    let t = env.subtickets(size, false);
    (env, t)
}

fn stopped_sibling() -> (Env, Vec<String>, Director) {
    let (env, t) = shared(2);
    *env.builder.stalls.lock().unwrap() = Some(t[1].clone());
    let mut director = env.director();
    env.until(&mut director, |d| {
        d.state().runs.get(&t[1]).is_some_and(|r| r.running)
            && env.builder.stalls.lock().unwrap().is_none()
    });
    request_stop(&env.dirs, None, &t[1]).unwrap();
    env.until(&mut director, |d| run(d, &t[1]).stopped && !d.busy());
    for _ in 0..3 {
        director.tick(&env.settings).unwrap();
        director.skip(61);
    }
    (env, t, director)
}

fn answer(env: &Env, director: &Director, ticket: &str, key: &str) {
    let held = &run(director, ticket).cards;
    assert_eq!(held.len(), 1, "{held:?}");
    CardStore::new(env.dirs.cards_file())
        .append_answered(&held[0], key, None, time::OffsetDateTime::now_utc())
        .unwrap();
}

#[test]
fn a_child_the_queue_never_starts_does_not_hold_the_pull_request() {
    let (env, t) = shared(2);
    let path = env.ws.tickets_dir().join(format!("{}.md", t[1]));
    let mut file = Ticket::read(&path).unwrap();
    file.state = State::InProgress;
    file.save(&path).unwrap();
    allow_agent_ready(&env.dirs, &env.ws, &file).unwrap();
    let mut director = env.director();
    env.until(&mut director, |d| {
        !d.busy()
            && d.state()
                .runs
                .get(&t[0])
                .is_some_and(|r| matches!(r.todo, Todo::OpenPr | Todo::Watch))
    });
    for _ in 0..3 {
        director.tick(&env.settings).unwrap();
        director.skip(61);
    }
    assert_eq!(env.hub.prs.lock().unwrap().len(), 1);
}

#[test]
fn a_stopped_sibling_raises_one_card_that_says_so() {
    let (env, t, director) = stopped_sibling();
    assert_eq!(env.hub.prs.lock().unwrap().len(), 0);
    let held = &run(&director, &t[1]).cards;
    assert_eq!(held.len(), 1, "{held:?}");
    let cards = CardStore::new(env.dirs.cards_file()).load().unwrap();
    assert_eq!(cards.find(&held[0]).unwrap().meta["type"], "ghost-stopped");
}

#[test]
fn opening_without_a_stopped_sibling_opens_the_pull_request() {
    let (env, t, mut director) = stopped_sibling();
    answer(&env, &director, &t[1], "no");
    env.until(&mut director, |d| run(d, &t[0]).number != 0);
    assert!(run(&director, &t[1]).failed);
    assert_eq!(env.hub.prs.lock().unwrap().len(), 1);
}

#[test]
fn going_on_with_a_stopped_sibling_lets_both_into_one_pull_request() {
    let (env, t, mut director) = stopped_sibling();
    answer(&env, &director, &t[1], "yes");
    env.until(&mut director, |d| {
        t.iter().all(|t| run(d, t).todo == Todo::Watch)
    });
    assert!(!stop_requests(&env.dirs, &env.ws).contains(&t[1]));
    assert_eq!(env.hub.prs.lock().unwrap().len(), 1);
    let with = t.iter().filter(|t| run(&director, t).with.is_some());
    assert_eq!(with.count(), 1);
}

#[test]
fn a_shared_branch_after_a_squash_merge_leaves_the_merged_commits_behind() {
    let (mut env, t) = shared(2);
    env.settings.repos[0].method = settings::MergeMethod::Squash;
    env.settings.save_to(&env.dirs).unwrap();
    env.allow(&t[1], false);
    let mut director = env.opened(&t[..1]);
    *env.builder.breaks.lock().unwrap() = Some(t[1].clone());
    env.allow(&t[1], true);
    env.until(&mut director, |d| {
        d.state()
            .runs
            .get(&t[1])
            .is_some_and(|r| !r.cards.is_empty())
    });
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| run(d, &t[0]).merged);
    env.hub.hold.store(true, Ordering::SeqCst);
    answer(&env, &director, &t[1], "yes");
    env.until(&mut director, |d| run(d, &t[1]).number != 0);
    let first = run(&director, &t[0]).head.clone();
    let branch = env.hub.prs.lock().unwrap()[1].head.clone();
    let out = Command::new("git")
        .args(["merge-base", "--is-ancestor", &first])
        .arg(format!("origin/{branch}"))
        .current_dir(&env.settings.repos[0].path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn a_follower_shows_the_pull_request_of_the_run_it_joined() {
    let (env, t) = shared(2);
    let mut director = env.director();
    env.until(&mut director, |d| {
        t.iter()
            .all(|t| d.state().runs.get(t).is_some_and(|r| r.todo == Todo::Watch))
    });
    let state = director.state();
    let follower = state.runs.values().find(|r| r.with.is_some()).unwrap();
    let leader = &state.runs[follower.with.as_ref().unwrap()];
    let shown = pr_of(state, leader);
    assert!(shown.is_some());
    assert_eq!(pr_of(state, follower), shown);
}

fn squashed_and_held(size: usize) -> (Env, Vec<String>, Director) {
    let (mut env, t) = shared(size);
    env.settings.repos[0].method = settings::MergeMethod::Squash;
    env.settings.save_to(&env.dirs).unwrap();
    for later in &t[1..] {
        env.allow(later, false);
    }
    let mut director = env.opened(&t[..1]);
    *env.builder.breaks.lock().unwrap() = Some(t[1].clone());
    env.allow(&t[1], true);
    env.until(&mut director, |d| {
        d.state()
            .runs
            .get(&t[1])
            .is_some_and(|r| !r.cards.is_empty())
    });
    (env, t, director)
}

fn merge_first(env: &Env, t: &[String], director: &mut Director) {
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(director, |d| run(d, &t[0]).merged);
    env.hub.hold.store(true, Ordering::SeqCst);
}

#[test]
fn commits_pushed_after_an_unseen_merge_survive_the_next_sibling() {
    let (env, t, mut director) = squashed_and_held(3);
    director.tick(&env.settings).unwrap();
    let pr = PrRef {
        repo: "acme/widget".into(),
        number: 1,
    };
    let head = env.hub.view(&pr).unwrap().head;
    env.hub.merge(&pr, MergeMethod::Squash, &head).unwrap();
    answer(&env, &director, &t[1], "yes");
    let end = Instant::now() + Duration::from_secs(90);
    while run(&director, &t[1]).with.is_none() {
        assert!(Instant::now() < end, "{:#?}", director.state());
        director.tick(&env.settings).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    env.allow(&t[2], true);
    env.until(&mut director, |d| {
        run(d, &t[0]).merged
            && d.state()
                .runs
                .get(&t[2])
                .is_some_and(|r| r.todo == Todo::Watch)
            && run(d, &t[1]).todo == Todo::Watch
    });
    let branch = env.hub.prs.lock().unwrap()[0].head.clone();
    let pushed = git(&env.hub.bare, &["diff", "--name-only", "main", &branch]);
    assert!(pushed.contains(&format!("{}-", t[1])), "{pushed}");
    assert!(!run(&director, &t[1]).merged);
}

#[test]
fn another_branch_in_the_worktree_is_not_rewritten() {
    let (env, t, mut director) = squashed_and_held(2);
    merge_first(&env, &t, &mut director);
    *env.builder.meddles.lock().unwrap() = Some((t[1].clone(), Meddle::Switch));
    answer(&env, &director, &t[1], "yes");
    env.until(&mut director, |d| {
        env.builder.mine.lock().unwrap().is_some()
            && (!run(d, &t[1]).cards.is_empty() || run(d, &t[1]).number != 0)
    });
    let now = git(&run(&director, &t[1]).worktree, &["rev-parse", "mine"]);
    assert_eq!(Some(now), env.builder.mine.lock().unwrap().clone());
}

#[test]
fn a_dirty_worktree_is_not_a_conflict_and_keeps_its_changes() {
    let (env, t, mut director) = squashed_and_held(2);
    merge_first(&env, &t, &mut director);
    *env.builder.meddles.lock().unwrap() = Some((t[1].clone(), Meddle::Dirty));
    answer(&env, &director, &t[1], "yes");
    env.until(&mut director, |d| {
        env.builder.meddles.lock().unwrap().is_none()
            && !d.busy()
            && (!run(d, &t[1]).cards.is_empty() || run(d, &t[1]).failures.is_some())
    });
    let held = run(&director, &t[1]);
    assert_eq!(held.failures, None);
    let kept = fs::read_to_string(held.worktree.join("CLAUDE.md")).unwrap();
    assert_eq!(kept, "not committed\n");
}

#[test]
fn a_conflict_with_the_merged_work_goes_to_fixing_for_the_whole_branch() {
    let (env, t, mut director) = {
        let (mut env, t) = shared(3);
        env.settings.repos[0].method = settings::MergeMethod::Squash;
        env.settings.save_to(&env.dirs).unwrap();
        env.allow(&t[1], false);
        env.allow(&t[2], false);
        let mut director = env.opened(&t[..1]);
        env.builder
            .writes
            .lock()
            .unwrap()
            .insert(t[1].clone(), ("same.txt".into(), "the ghost's\n".into()));
        *env.builder.breaks.lock().unwrap() = Some(t[1].clone());
        env.allow(&t[1], true);
        env.until(&mut director, |d| {
            d.state()
                .runs
                .get(&t[1])
                .is_some_and(|r| !r.cards.is_empty())
        });
        (env, t, director)
    };
    merge_first(&env, &t, &mut director);
    env.builder.writes.lock().unwrap().clear();
    env.hub.commit_on("main", "same.txt", "somebody's\n");
    env.allow(&t[2], true);
    answer(&env, &director, &t[1], "yes");
    env.until(&mut director, |d| run(d, &t[1]).failures.is_some());
    let failed = run(&director, &t[1]);
    let said = failed.failures.clone().unwrap();
    assert!(said.contains("git rebase --onto origin/main"), "{said}");
    assert_eq!(failed.todo, Todo::Fix);
    assert_eq!(failed.base, env.hub.oid("main"));
    assert_eq!(run(&director, &t[2]).base, failed.base);
    let status = git(&failed.worktree, &["status"]);
    assert!(!status.contains("rebase"), "{status}");
    assert_eq!(env.hub.prs.lock().unwrap().len(), 1);
}

#[test]
fn an_answer_to_an_older_card_does_not_start_a_stopped_ghost_again() {
    let (env, t) = shared(1);
    *env.builder.breaks.lock().unwrap() = Some(t[0].clone());
    let mut director = env.director();
    env.until(&mut director, |d| {
        d.state()
            .runs
            .get(&t[0])
            .is_some_and(|r| !r.cards.is_empty())
    });
    request_stop(&env.dirs, None, &t[0]).unwrap();
    env.until(&mut director, |d| run(d, &t[0]).stopped);
    answer(&env, &director, &t[0], "yes");
    env.until(&mut director, |d| run(d, &t[0]).cards.is_empty());
    assert!(run(&director, &t[0]).stopped);
    assert!(stop_requests(&env.dirs, &env.ws).contains(&t[0]));
}

#[test]
fn clean_up_leaves_a_worktree_another_workspaces_run_uses() {
    let env = Env::may_merge(MergeRule::WhenGreen);
    let t = env.stack(1);
    drop(env.opened(&t));
    let path = env.dirs.usage_file().with_file_name("ghosts.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let mut other = doc["runs"][0].clone();
    other["workspace"] = "another".into();
    doc["runs"].as_array_mut().unwrap().push(other);
    fs::write(&path, doc.to_string()).unwrap();

    let mut director = env.director();
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| run(d, &t[0]).merged);
    assert!(run(&director, &t[0]).worktree.exists());
}

#[test]
fn a_shortened_ci_log_is_kept_per_workspace() {
    let env = Env::may_merge(MergeRule::default());
    let t = env.stack(1);
    let mut director = env.opened(&t);
    env.hub.long.store(true, Ordering::SeqCst);
    env.hub
        .failing
        .store(run(&director, &t[0]).number, Ordering::SeqCst);
    env.hub.hold.store(false, Ordering::SeqCst);
    env.until(&mut director, |d| run(d, &t[0]).failures.is_some());
    let name = format!("{}-{}-0.txt", t[0], &workspace_hash(&env.ws)[..8]);
    let kept = env
        .dirs
        .data_dir()
        .join("output")
        .join("ghost-ci")
        .join(&name);
    assert!(kept.is_file(), "{name}");
}
