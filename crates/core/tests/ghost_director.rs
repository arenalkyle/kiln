//! The director with real Tickets and worktrees, and a runner that stands in for Claude.

#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kiln_core::cards::{Card, CardKind, CardStore, DECISION_META, PASSED, Resolution};
use kiln_core::events::{KilnEvent, append_line, format_ts, kiln_line};
use kiln_core::ghost::director::{
    Director, EVERY, Programs, Runner, State, load_runs, load_state_of, request_start,
    request_stop, stop_requests, take_back_stop, take_start_requests,
};
use kiln_core::ghost::queue;
use kiln_core::ghost::run::{Job, Outcome, Prompt, Report, Step, StepResult};
use kiln_core::ghost::stage::{Run, Stage, Todo};
use kiln_core::ghost::take::{give_back, link, links, take_over, takeover_refusal};
use kiln_core::ghost::{answer_prompt, prepare_work};
use kiln_core::git::worktree::Worktrees;
use kiln_core::index::{Index, SyncOptions, workspace_hash};
use kiln_core::review::schema::{Finding, Findings, Severity};
use kiln_core::session::{Binding, SessionId, workspace_key_of};
use kiln_core::settings::{Account, Repo, Settings};
use kiln_core::ticket::switch_agent_ready;
use kiln_core::ticket::{AGENT_READY_LABEL, Ticket, TicketId, allow_agent_ready, create_ticket};
use kiln_core::{Dirs, Error, Result, Workspace};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Default)]
struct Fake {
    jobs: Mutex<Vec<(String, Job, bool)>>,
    /// The account of each step.
    accounts: Mutex<Vec<Option<String>>>,
    /// The next review finds something.
    finds: AtomicBool,
    checks: Mutex<VecDeque<Option<String>>>,
    /// The next step ends in an error.
    broken: AtomicBool,
    /// Steps do not end until they are stopped.
    hang: AtomicBool,
    /// Checks do not end until they are stopped.
    hang_checks: AtomicBool,
    /// Fixing steps do not end until they are stopped.
    hang_fix: AtomicBool,
    /// The same for reviewing steps.
    hang_review: AtomicBool,
    /// What resumed conversations were told.
    resumed: Mutex<Vec<String>>,
    commits_hook: AtomicBool,
    commits_agent: AtomicBool,
    asks: Mutex<Option<(Workspace, Dirs)>>,
}

fn sync(ws: &Workspace, dirs: &Dirs) {
    Index::open(ws, dirs)
        .unwrap()
        .sync_sessions_and_cards(dirs, &[], &SyncOptions::default())
        .unwrap();
}

fn ghost_card(ws: &Workspace, dirs: &Dirs, id: &SessionId, ticket: &str) -> String {
    let key = workspace_key_of(ws);
    let now = OffsetDateTime::now_utc();
    let log = dirs.events_dir().join(format!("{id}.jsonl"));
    fs::create_dir_all(dirs.events_dir()).unwrap();
    let events = [
        KilnEvent::SessionStarted {
            binding: Binding::Ticket(ticket.into()),
            workspace: key.clone(),
            cwd: "/w".into(),
            agent: "claude".into(),
            branch: None,
            pid: None,
            resumed_from: None,
        },
        KilnEvent::SessionEnded {
            reason: "ghost step over".into(),
        },
    ];
    for event in events {
        append_line(&log, &kiln_line(id.as_str(), now, &event)).unwrap();
    }
    let mut card = Card::new(CardKind::Decision, "Which one?", key);
    card.session = Some(id.clone());
    card.ticket = Some(ticket.into());
    card.meta = serde_json::json!({ "type": DECISION_META });
    CardStore::new(dirs.cards_file())
        .append_created(&card)
        .unwrap();
    card.id
}

fn asked(ws: &Workspace, dirs: &Dirs, step: &Step) -> Vec<String> {
    let id = step.id.clone().unwrap();
    let saved = Some(id.to_string());
    let end = Instant::now() + Duration::from_secs(30);
    while !load_runs(dirs).unwrap().iter().any(|r| r.session == saved) {
        assert!(Instant::now() < end, "the step was never saved");
        std::thread::sleep(Duration::from_millis(5));
    }
    ghost_card(ws, dirs, &id, &step.ticket);
    sync(ws, dirs);
    let log = CardStore::new(dirs.cards_file()).load().unwrap();
    let cards = log
        .open()
        .filter(|c| c.session.as_ref() == Some(&id))
        .map(|c| c.id.clone())
        .collect();
    sync(ws, dirs);
    cards
}

impl Runner for Fake {
    fn step(&self, _: &Settings, step: &Step, stop: &AtomicBool) -> Result<StepResult> {
        let resumed = matches!(step.prompt, Prompt::Resume { .. });
        self.jobs
            .lock()
            .unwrap()
            .push((step.ticket.clone(), step.job, resumed));
        self.accounts.lock().unwrap().push(step.account.clone());
        if self.broken.swap(false, Ordering::SeqCst) {
            return Err(Error::Session("no Claude".into()));
        }
        let fixing = matches!(step.job, Job::Fix(_)) && self.hang_fix.load(Ordering::SeqCst)
            || step.job == Job::Review && self.hang_review.load(Ordering::SeqCst);
        // As a real step: told to stop, or to finish after its tool call.
        let ends = || stop.load(Ordering::SeqCst) || step.finish.load(Ordering::SeqCst);
        while (fixing || self.hang.load(Ordering::SeqCst)) && !ends() {
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Prompt::Resume { text, .. } = &step.prompt {
            self.resumed.lock().unwrap().push(text.clone());
        }
        let commits = if self.commits_agent.load(Ordering::SeqCst) {
            Some((
                ".claude/agents/x.md",
                "---\nname: x\nhooks:\n  Stop: []\n---\n",
            ))
        } else if self.commits_hook.load(Ordering::SeqCst) {
            Some((".claude/settings.json", r#"{"hooks": {"Stop": []}}"#))
        } else {
            None
        };
        if step.job == Job::Build
            && let Some((name, text)) = commits
            && !step.worktree.join(name).exists()
        {
            fs::create_dir_all(step.worktree.join(name).parent().unwrap()).unwrap();
            fs::write(step.worktree.join(name), text).unwrap();
            git(&step.worktree, &["add", "-A"]);
            git(&step.worktree, &["commit", "-qm", "hook"]);
        }
        let conversation = match &step.prompt {
            Prompt::Named { conversation, .. } | Prompt::Resume { conversation, .. } => {
                conversation.clone()
            }
            Prompt::Task(_) => String::new(),
        };
        let asks = self.asks.lock().unwrap().take();
        let cards = asks.map_or_else(Vec::new, |(ws, dirs)| asked(&ws, &dirs, step));
        let outcome = if ends() {
            Outcome::Stopped
        } else if !cards.is_empty() {
            Outcome::Blocked(cards)
        } else if step.job == Job::Review {
            let found = self.finds.swap(false, Ordering::SeqCst).then(|| Finding {
                id: "1".into(),
                severity: Severity::High,
                file: "a".into(),
                line: None,
                title: "t".into(),
                detail: "d".into(),
                suggestion: None,
            });
            Outcome::Reviewed(Findings {
                summary: String::new(),
                findings: found.into_iter().collect(),
                dropped: 0,
            })
        } else {
            Outcome::Done(Report {
                done: true,
                title: "t".into(),
                body: "b".into(),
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

    fn checks(&self, _: &Path, _: &[String], stop: &AtomicBool) -> Result<Option<String>> {
        while self.hang_checks.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(self.checks.lock().unwrap().pop_front().flatten())
    }
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

struct Env {
    tmp: tempfile::TempDir,
    ws: Workspace,
    dirs: Dirs,
    settings: Settings,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        let repo = tmp.path().join("app");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["commit", "-qm", "start", "--allow-empty"]);
        let mut settings = Settings {
            repos: vec![Repo {
                name: "app".into(),
                path: repo,
                ..Repo::default()
            }],
            ..Settings::default()
        };
        settings.ghosts.on = true;
        settings.save_to(&dirs).unwrap();
        Self {
            tmp,
            ws,
            dirs,
            settings,
        }
    }

    fn ticket(&self, title: &str) -> String {
        let made = create_ticket(&self.ws, title, None).unwrap();
        let path = self.ws.tickets_dir().join(format!("{}.md", made.id));
        let mut t = Ticket::read(&path).unwrap();
        t.repo = Some("app".into());
        t.labels = vec![AGENT_READY_LABEL.into()];
        t.save(&path).unwrap();
        allow_agent_ready(&self.dirs, &self.ws, &t).unwrap();
        t.id.to_string()
    }

    fn state(&self) -> State {
        load_state_of(&self.dirs, &self.ws).unwrap().0
    }

    fn other(&self) -> Env {
        Env {
            ws: Workspace::init(self.tmp.path().join("other"), "kiln").unwrap(),
            tmp: tempfile::tempdir().unwrap(),
            dirs: self.dirs.clone(),
            settings: self.settings.clone(),
        }
    }

    fn director(&self, fake: &Arc<Fake>) -> Director {
        let runner: Arc<dyn Runner> = fake.clone();
        Director::new(self.ws.clone(), self.dirs.clone(), runner).unwrap()
    }

    fn until(&self, director: &mut Director, done: impl Fn(&Director) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !done(director) {
            assert!(Instant::now() < end, "{:#?}", director.state());
            director.tick(&self.settings).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn all_at(director: &Director, todo: Todo) -> bool {
    !director.state().runs.is_empty()
        && !director.busy()
        && director.state().runs.values().all(|r| r.todo == todo)
}

#[test]
fn two_ghosts_in_one_repository_go_their_way() {
    let e = Env::new();
    let (a, b) = (e.ticket("One"), e.ticket("Two"));
    let fake = Arc::new(Fake::default());
    fake.checks
        .lock()
        .unwrap()
        .push_back(Some("`cargo test` failed".into()));
    let mut director = e.director(&fake);
    assert!(
        Director::new(e.ws.clone(), e.dirs.clone(), fake.clone()).is_err(),
        "one director"
    );
    e.until(&mut director, |d| {
        d.state().runs.len() == 2 && all_at(d, Todo::OpenPr)
    });
    let jobs = fake.jobs.lock().unwrap().clone();
    assert_eq!(jobs.len(), 5, "{jobs:?}");
    let fixes: Vec<_> = jobs.iter().filter(|j| j.1 == Job::Fix(1)).collect();
    assert_eq!(fixes.len(), 1);
    assert!(fixes[0].2, "fixing goes on in the builder's conversation");
    assert!([a, b].contains(&fixes[0].0));
    assert_eq!(e.state(), *director.state());
}

#[test]
fn a_run_that_changes_a_hook_says_so() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.commits_hook.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let run = &director.state().runs[&id];
    assert_eq!(run.hook_change, Some(".claude/settings.json".into()));
    assert!(run.cards.is_empty(), "{:?}", run.cards);
    assert_eq!(e.state(), *director.state());
}

#[test]
fn a_run_that_writes_an_agent_with_hooks_says_so() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.commits_agent.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let run = &director.state().runs[&id];
    assert_eq!(run.hook_change, Some(".claude/agents/x.md".into()));
    let why = takeover_refusal(&e.dirs, &run.worktree).unwrap().unwrap();
    assert!(why.contains(".claude/agents/x.md"), "{why}");
}

#[test]
fn a_start_request_is_taken_once() {
    let e = Env::new();
    request_start(&e.dirs, &e.ws, Some("kiln-1")).unwrap();
    assert_eq!(
        take_start_requests(&e.dirs, &e.ws).unwrap(),
        [Some("kiln-1".to_owned())]
    );
    assert_eq!(
        take_start_requests(&e.dirs, &e.ws).unwrap(),
        Vec::<Option<String>>::new()
    );
}

#[test]
fn a_new_director_drops_old_start_requests() {
    let e = Env::new();
    request_start(&e.dirs, &e.ws, Some("kiln-1")).unwrap();
    let _director = e.director(&Arc::new(Fake::default()));
    assert_eq!(
        take_start_requests(&e.dirs, &e.ws).unwrap(),
        Vec::<Option<String>>::new()
    );
}

#[test]
fn a_step_that_ends_beside_unreadable_settings_is_recorded_as_ended() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    let file = e.dirs.settings_file();
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while director.state().runs[&id].todo == Todo::Build {
        assert!(Instant::now() < end, "{:#?}", director.state());
        let ticked = director.tick(&e.settings);
        assert!(ticked.is_ok(), "{ticked:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(director.state().runs[&id].todo, Todo::Check);
    let jobs = fake.jobs.lock().unwrap().clone();
    let built = jobs.iter().filter(|j| j.1 == Job::Build).count();
    assert_eq!(built, 1, "{jobs:?}");
}

struct Talks {
    fake: Fake,
    dirs: Dirs,
    workspace: String,
}

impl Runner for Talks {
    fn step(&self, settings: &Settings, step: &Step, stop: &AtomicBool) -> Result<StepResult> {
        if step.job == Job::Build {
            let id = step.id.as_ref().unwrap();
            let now = OffsetDateTime::now_utc();
            let started = KilnEvent::SessionStarted {
                binding: Binding::Scratch,
                workspace: self.workspace.clone(),
                cwd: step.worktree.to_string_lossy().into_owned(),
                agent: "claude".into(),
                branch: None,
                pid: None,
                resumed_from: None,
            };
            let transcript = self.dirs.events_dir().join(format!("{id}.transcript"));
            let said = serde_json::json!({
                "type": "assistant",
                "timestamp": (now + Duration::from_secs(1)).format(&Rfc3339).unwrap(),
                "message": {"id": "msg_01", "role": "assistant", "model": "claude-sonnet",
                    "usage": {"input_tokens": 10, "output_tokens": 5}},
            });
            let hook = serde_json::json!({"v": 1, "ts": format_ts(now), "session": id.as_str(),
                "payload": {"hook_event_name": "Stop",
                    "transcript_path": transcript.to_string_lossy()}});
            fs::create_dir_all(self.dirs.events_dir()).unwrap();
            fs::write(&transcript, format!("{said}\n")).unwrap();
            let log = self.dirs.events_dir().join(format!("{id}.jsonl"));
            append_line(&log, &kiln_line(id.as_str(), now, &started)).unwrap();
            append_line(&log, &format!("{hook}\n")).unwrap();
        }
        self.fake.step(settings, step, stop)
    }

    fn checks(&self, at: &Path, run: &[String], stop: &AtomicBool) -> Result<Option<String>> {
        self.fake.checks(at, run, stop)
    }
}

#[test]
fn a_step_books_the_tokens_of_its_transcript() {
    let e = Env::new();
    let id = e.ticket("One");
    let runner = Arc::new(Talks {
        fake: Fake::default(),
        dirs: e.dirs.clone(),
        workspace: workspace_key_of(&e.ws),
    });
    let mut director = Director::new(e.ws.clone(), e.dirs.clone(), runner).unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let booked: u64 = director.state().runs[&id].tokens.values().sum();
    assert_eq!(booked, 15);
}

#[test]
fn a_restart_goes_on_and_a_stop_waits_for_the_next_start() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    assert!(director.busy());
    drop(director);
    let run = e.state().runs[&id].clone();
    assert!(!run.running && run.todo == Todo::Build, "{run:?}");

    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    request_stop(&e.dirs, None, &id).unwrap();
    e.until(&mut director, |d| !d.busy());
    assert!(director.state().runs[&id].stopped);

    fake.hang.store(false, Ordering::SeqCst);
    take_back_stop(&e.ws, &e.dirs, &e.settings, Some(&id)).unwrap();
    director.restart(Some(&id)).unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
}

#[test]
fn taking_one_ticket_out_of_a_stop_of_all_leaves_the_others_stopped() {
    let e = Env::new();
    let (run, queued) = (e.ticket("One"), e.ticket("Two"));
    let fake = Arc::new(Fake::default());
    let mut settings = e.settings.clone();
    settings.ghosts.max_running = 1;
    let mut director = e.director(&fake);
    director.tick(&settings).unwrap();
    drop(director);
    let runs = e.state().runs;
    assert_eq!(runs.len(), 1);
    let (run, queued) = if runs.contains_key(&run) {
        (run, queued)
    } else {
        (queued, run)
    };
    let third = e.ticket("Three");

    request_stop(&e.dirs, None, EVERY).unwrap();
    take_back_stop(&e.ws, &e.dirs, &settings, Some(&third)).unwrap();
    assert_eq!(stop_requests(&e.dirs, &e.ws), BTreeSet::from([run, queued]));
}

#[test]
fn a_blocked_ticket_is_held_and_covered_by_a_stop_of_all() {
    let e = Env::new();
    let (blocker, blocked) = (e.ticket("One"), e.ticket("Two"));
    assert_eq!((blocker.as_str(), blocked.as_str()), ("kiln-1", "kiln-2"));
    let path = e.ws.tickets_dir().join(format!("{blocker}.md"));
    let mut file = Ticket::read(&path).unwrap();
    let second = e.ws.tickets_dir().join(format!("{blocked}.md"));
    file.blocks = vec![Ticket::read(&second).unwrap().id];
    file.save(&path).unwrap();
    allow_agent_ready(&e.dirs, &e.ws, &file).unwrap();

    let queue = queue::read(&e.ws, &e.dirs, &e.settings, &BTreeMap::new()).unwrap();
    assert_eq!(queue.held.get("kiln-2"), Some(&blocker));

    request_stop(&e.dirs, None, EVERY).unwrap();
    take_back_stop(&e.ws, &e.dirs, &e.settings, Some(&blocker)).unwrap();
    assert!(stop_requests(&e.dirs, &e.ws).contains("kiln-2"));
}

#[test]
fn a_question_asked_in_a_step_holds_the_run_although_a_sync_runs_before_it_is_recorded() {
    let e = Env::new();
    let ticket = e.ticket("One");
    let fake = Arc::new(Fake::default());
    *fake.asks.lock().unwrap() = Some((e.ws.clone(), e.dirs.clone()));
    let mut director = e.director(&fake);
    e.until(&mut director, |d| {
        !d.busy() && d.state().runs.values().any(|r| !r.running)
    });
    sync(&e.ws, &e.dirs);
    director.tick(&e.settings).unwrap();

    let run = e.state().runs.remove(&ticket).unwrap();
    assert_eq!(run.stage(), Stage::Waiting, "{run:#?}");
    let cards = CardStore::new(e.dirs.cards_file()).load().unwrap();
    assert_eq!(run.cards.len(), 1);
    assert!(cards.find(&run.cards[0]).unwrap().is_open());
}

#[test]
fn a_dead_directors_step_keeps_its_question_only_until_the_next_one_marks_it_lost() {
    let e = Env::new();
    let ticket = e.ticket("One");
    let id = SessionId::generate();
    let card = ghost_card(&e.ws, &e.dirs, &id, &ticket);
    let mut run = Run::new(&ticket);
    run.workspace = workspace_key_of(&e.ws);
    run.running = true;
    run.session = Some(id.to_string());
    save_run(&e.dirs, &run);
    let open = || {
        let log = CardStore::new(e.dirs.cards_file()).load().unwrap();
        log.find(&card).unwrap().is_open()
    };
    sync(&e.ws, &e.dirs);
    assert!(open());

    let mut director = e.director(&Arc::new(Fake::default()));
    director.tick(&e.settings).unwrap();
    sync(&e.ws, &e.dirs);
    assert!(!open());
}

#[test]
fn a_passed_card_a_run_waits_on_fails_the_run_instead_of_resuming_it() {
    let e = Env::new();
    let ticket = e.ticket("One");
    let card = ghost_card(&e.ws, &e.dirs, &SessionId::generate(), &ticket);
    sync(&e.ws, &e.dirs);
    let mut run = Run::new(&ticket);
    run.workspace = workspace_key_of(&e.ws);
    run.cards = vec![card];
    save_run(&e.dirs, &run);

    let fake = Arc::new(Fake::default());
    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();

    let run = e.state().runs.remove(&ticket).unwrap();
    assert_eq!(run.stage(), Stage::Failed, "{run:#?}");
    assert!(run.pending.is_none());
    assert!(fake.jobs.lock().unwrap().is_empty());
}

#[test]
fn a_passed_card_never_yields_an_answer_prompt() {
    for kind in [
        DECISION_META,
        "ghost_permission",
        "ghost_stuck",
        "ghost-stopped",
    ] {
        let mut card = Card::new(CardKind::Decision, "Go on?", "/w");
        card.meta = serde_json::json!({ "type": kind });
        card.resolved = Some(Resolution {
            option_key: PASSED.into(),
            at: OffsetDateTime::now_utc(),
            text: Some("yes".into()),
        });
        assert_eq!(answer_prompt(&card), None, "{kind}");
    }
}

fn save_run(dirs: &Dirs, run: &Run) {
    let file = dirs.usage_file().with_file_name("ghosts.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let saved = serde_json::json!({ "v": 2, "runs": [run] });
    fs::write(file, saved.to_string()).unwrap();
}

#[test]
fn another_workspace_leaves_a_run_alone() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    drop(director);
    let before = e.state().runs[&id].clone();
    assert!(!before.workspace.is_empty());

    // The other Workspace has a Ticket of the same ID, allowed for a Ghost too.
    let other = Env {
        ws: Workspace::init(e.tmp.path().join("other"), "kiln").unwrap(),
        tmp: tempfile::tempdir().unwrap(),
        dirs: e.dirs.clone(),
        settings: e.settings.clone(),
    };
    assert_eq!(other.ticket("Another"), id);
    let mut director = other.director(&fake);
    director.tick(&other.settings).unwrap();
    drop(director);
    assert_eq!(e.state().runs[&id], before);
}

#[test]
fn checks_stopped_by_quitting_neither_pass_nor_start_a_fixing_round() {
    // Checks that did not run say nothing; a killed one says it failed.
    for said in [None, Some("`cargo test` was killed".to_owned())] {
        let e = Env::new();
        let id = e.ticket("One");
        let fake = Arc::new(Fake::default());
        fake.hang_checks.store(true, Ordering::SeqCst);
        fake.checks.lock().unwrap().push_back(said);
        let mut director = e.director(&fake);
        e.until(&mut director, |d| {
            d.busy() && d.state().runs[&id].todo == Todo::Check
        });
        director.shutdown().unwrap();
        let run = &director.state().runs[&id];
        assert_eq!((run.todo, run.round), (Todo::Check, 0), "{run:?}");
        assert!(!run.running && run.failures.is_none(), "{run:?}");
    }
}

#[test]
fn checks_killed_with_kiln_start_no_fixing_round() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang_checks.store(true, Ordering::SeqCst);
    let said = Some("`cargo test` was killed".to_owned());
    fake.checks.lock().unwrap().push_back(said);
    let mut director = e.director(&fake);
    e.until(&mut director, |d| {
        d.busy() && d.state().runs[&id].todo == Todo::Check
    });

    kiln_core::process_trees::end_all();
    fake.hang_checks.store(false, Ordering::SeqCst);
    let mut full = e.settings.clone();
    full.ghosts.max_running = 0;
    let end = Instant::now() + Duration::from_secs(60);
    while director.busy() {
        assert!(Instant::now() < end, "{:#?}", director.state());
        director.tick(&full).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }

    let run = &director.state().runs[&id];
    assert_eq!((run.todo, run.round), (Todo::Check, 0), "{run:?}");
    assert!(run.failures.is_none(), "{run:?}");
}

#[test]
fn a_fixing_step_that_was_lost_once_is_still_told_what_failed() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.checks
        .lock()
        .unwrap()
        .push_back(Some("`cargo test` failed".into()));
    fake.hang_fix.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    e.until(&mut director, |d| {
        d.busy() && d.state().runs[&id].todo == Todo::Fix
    });
    drop(director);
    fake.hang_fix.store(false, Ordering::SeqCst);
    fake.resumed.lock().unwrap().clear();
    // As after its process was found gone.
    let path = e.dirs.usage_file().with_file_name("ghosts.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    saved["runs"][0]["lost"] = 1.into();
    fs::write(&path, saved.to_string()).unwrap();
    let mut director = e.director(&fake);
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let resumed = fake.resumed.lock().unwrap();
    assert!(resumed[0].contains("`cargo test` failed"), "{resumed:?}");
}

#[test]
fn a_step_that_breaks_down_raises_a_card_and_a_yes_tries_again() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.broken.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    e.until(&mut director, |d| {
        d.state()
            .runs
            .get(&id)
            .is_some_and(|r| r.stage() == Stage::Waiting)
    });
    let card = director.state().runs[&id].cards[0].clone();
    CardStore::new(e.dirs.cards_file())
        .append_resolved(&card, "yes", time::OffsetDateTime::now_utc())
        .unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let first = fake.jobs.lock().unwrap().clone();
    assert!(!first[1].2, "Claude never ran, so the step starts anew");
}

#[test]
fn a_check_command_that_fails_says_what_it_printed() {
    let e = Env::new();
    let programs = Programs {
        ws: e.ws.clone(),
        dirs: e.dirs.clone(),
        hook: e.tmp.path().join("kiln-hook"),
    };
    let stop = AtomicBool::new(false);
    let checks = |lines: &[&str]| {
        let lines: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
        programs.checks(&e.tmp.path().join("app"), &lines, &stop)
    };
    assert_eq!(checks(&["git --version"]).unwrap(), None);
    let failed = checks(&["git --version", "git no-such-command"])
        .unwrap()
        .unwrap();
    assert!(failed.contains("no-such-command"), "{failed}");
}

#[test]
fn a_ticket_taken_over_in_any_stage_waits_until_it_is_given_back() {
    for stage in [Todo::Build, Todo::Check, Todo::Review, Todo::Fix] {
        let e = Env::new();
        let id = e.ticket("One");
        let fake = Arc::new(Fake::default());
        match stage {
            Todo::Build => fake.hang.store(true, Ordering::SeqCst),
            Todo::Check => fake.hang_checks.store(true, Ordering::SeqCst),
            Todo::Fix => {
                fake.hang_fix.store(true, Ordering::SeqCst);
                let failed = Some("`cargo test` failed".into());
                fake.checks.lock().unwrap().push_back(failed);
            }
            _ => fake.hang_review.store(true, Ordering::SeqCst),
        }
        let mut director = e.director(&fake);
        director.tick(&e.settings).unwrap();
        e.until(&mut director, |d| d.state().runs[&id].todo == stage);
        take_over(&e.dirs, &e.ws, &id).unwrap();
        e.until(&mut director, |d| !d.busy() && d.state().runs[&id].taken);
        fake.hang.store(false, Ordering::SeqCst);
        fake.hang_fix.store(false, Ordering::SeqCst);
        fake.hang_checks.store(false, Ordering::SeqCst);
        fake.hang_review.store(false, Ordering::SeqCst);

        let run = director.state().runs[&id].clone();
        assert!(!run.stopped && !run.running, "{run:?}");
        let jobs = fake.jobs.lock().unwrap().len();
        for _ in 0..3 {
            assert!(director.tick(&e.settings).unwrap().is_empty(), "{stage:?}");
        }
        assert_eq!(fake.jobs.lock().unwrap().len(), jobs);

        give_back(&e.dirs, &e.ws, &id).unwrap();
        e.until(&mut director, |d| all_at(d, Todo::OpenPr));
        assert!(!director.state().runs[&id].taken);
    }
}

#[test]
fn work_given_back_uncommitted_is_committed_by_a_fixing_step() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));

    take_over(&e.dirs, &e.ws, &id).unwrap();
    director.tick(&e.settings).unwrap();
    let worktree = director.state().runs[&id].worktree.clone();
    fs::write(worktree.join("mine.txt"), "by hand").unwrap();
    give_back(&e.dirs, &e.ws, &id).unwrap();
    director.tick(&e.settings).unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));

    let fixed = fake.jobs.lock().unwrap().iter().any(|j| j.1 == Job::Fix(1));
    assert!(fixed);
}

#[test]
fn a_ticket_held_before_its_run_is_not_started() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    take_over(&e.dirs, &e.ws, &id).unwrap();
    let mut director = e.director(&fake);
    assert!(director.tick(&e.settings).unwrap().is_empty());
}

#[test]
fn a_give_back_with_no_director_is_gone_on_from_by_the_next() {
    let e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let worktree = director.state().runs[&id].worktree.clone();
    drop(director);

    take_over(&e.dirs, &e.ws, &id).unwrap();
    link(&e.dirs, &e.ws, &id, "mine").unwrap();
    assert_eq!(links(&e.dirs, &e.ws).unwrap()[&id], "mine");
    fs::write(worktree.join("mine.txt"), "by hand").unwrap();
    give_back(&e.dirs, &e.ws, &id).unwrap();
    link(&e.dirs, &e.ws, &id, "late").unwrap();
    assert!(links(&e.dirs, &e.ws).unwrap().is_empty());

    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let jobs = fake.jobs.lock().unwrap();
    assert_eq!(jobs.iter().filter(|j| j.1 == Job::Fix(1)).count(), 1);
}

#[test]
fn two_workspaces_with_the_same_ticket_id_keep_both_runs() {
    let a = Env::new();
    let id = a.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let mut director = a.director(&fake);
    director.tick(&a.settings).unwrap();
    drop(director);

    let b = a.other();
    assert_eq!(b.ticket("Another"), id);
    let mut director = b.director(&fake);
    director.tick(&b.settings).unwrap();
    drop(director);

    let runs = load_runs(&a.dirs).unwrap();
    assert_eq!(runs.len(), 2, "{runs:#?}");
    assert_ne!(runs[0].workspace, runs[1].workspace);
}

#[test]
fn a_stop_in_one_workspace_leaves_the_other_running() {
    let a = Env::new();
    let b = a.other();
    request_stop(&a.dirs, Some(&a.ws), "kiln-1").unwrap();
    assert_eq!(
        stop_requests(&a.dirs, &a.ws),
        BTreeSet::from(["kiln-1".to_owned()])
    );
    assert_eq!(stop_requests(&a.dirs, &b.ws), BTreeSet::new());
}

#[test]
fn a_state_file_of_version_1_loads() {
    let a = Env::new();
    let file = a.dirs.usage_file().with_file_name("ghosts.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let old = serde_json::json!({
        "v": 1,
        "runs": { "kiln-1": { "ticket": "kiln-1", "todo": Todo::Build } },
    });
    fs::write(&file, old.to_string()).unwrap();

    let (state, elsewhere) = load_state_of(&a.dirs, &a.ws).unwrap();
    assert_eq!(state.runs.keys().collect::<Vec<_>>(), ["kiln-1"]);
    assert_eq!(state.runs["kiln-1"].workspace, workspace_key_of(&a.ws));
    assert!(elsewhere.is_empty(), "{elsewhere:#?}");
}

#[test]
fn a_stop_file_of_bare_ids_stops_them_in_every_workspace() {
    let a = Env::new();
    let b = a.other();
    let file = a.dirs.usage_file().with_file_name("ghosts-stop.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"["kiln-1"]"#).unwrap();
    let both = BTreeSet::from(["kiln-1".to_owned()]);
    assert_eq!(stop_requests(&a.dirs, &a.ws), both);
    assert_eq!(stop_requests(&a.dirs, &b.ws), both);
}

#[test]
fn taking_one_ticket_out_of_a_stop_of_all_keeps_other_workspaces_stopped() {
    let a = Env::new();
    let b = a.other();
    let id = b.ticket("Another");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let mut director = b.director(&fake);
    director.tick(&b.settings).unwrap();
    drop(director);
    assert_eq!(a.ticket("One"), id);

    request_stop(&a.dirs, None, "*").unwrap();
    take_back_stop(&a.ws, &a.dirs, &a.settings, Some(&id)).unwrap();
    assert!(stop_requests(&a.dirs, &b.ws).contains(&id));
    assert!(!stop_requests(&a.dirs, &a.ws).contains(&id));
}

fn started(e: &Env, id: &str, fake: &Arc<Fake>) -> (std::path::PathBuf, String) {
    let mut director = e.director(fake);
    director.tick(&e.settings).unwrap();
    drop(director);
    let tree = e.state().runs[id].worktree.clone();
    let branch = Worktrees::new(&e.dirs)
        .list()
        .unwrap()
        .into_iter()
        .find(|w| w.path == tree)
        .unwrap()
        .branch;
    (tree, branch)
}

#[test]
fn two_workspaces_with_the_same_ticket_id_get_their_own_worktrees() {
    let a = Env::new();
    let id = a.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let first = started(&a, &id, &fake);
    let b = a.other();
    assert_eq!(b.ticket("One"), id);
    let second = started(&b, &id, &fake);

    let plain = Worktrees::new(&a.dirs).path_for("app", &id);
    assert_eq!(first.0, plain);
    assert_ne!(second.0, first.0);
    assert_ne!(second.1, first.1);
    let suffix = &workspace_hash(&b.ws)[..8];
    assert_eq!(second.1, format!("{}-{suffix}", first.1));
    assert_eq!(second.0, plain.with_file_name(format!("{id}-{suffix}")));

    for (e, (tree, branch)) in [(&a, &first), (&b, &second)] {
        let work = prepare_work(&e.ws, &e.dirs, &e.settings, &id, None).unwrap();
        assert_eq!((&work.worktree.path, &work.worktree.branch), (tree, branch));
    }
}

#[test]
fn a_worktree_stays_its_workspaces_after_that_run_is_dropped() {
    let a = Env::new();
    let id = a.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let first = started(&a, &id, &fake);
    git(&first.0, &["commit", "-qm", "work", "--allow-empty"]);
    let runs = a.dirs.usage_file().with_file_name("ghosts.json");
    fs::write(runs, r#"{"v":2,"runs":[]}"#).unwrap();
    let b = a.other();
    assert_eq!(b.ticket("One"), id);
    let second = started(&b, &id, &fake);

    assert_ne!(second.0, first.0);
    let suffix = &workspace_hash(&b.ws)[..8];
    assert_eq!(second.1, format!("{}-{suffix}", first.1));
}

#[test]
fn a_branch_another_workspace_left_behind_is_not_checked_out_again() {
    let a = Env::new();
    let id = a.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let first = started(&a, &id, &fake);
    Worktrees::new(&a.dirs).remove(&first.0).unwrap();
    let mut b = a.other();
    b.settings.repos[0].name = "app2".into();
    b.settings.save_to(&b.dirs).unwrap();
    let made = create_ticket(&b.ws, "One", None).unwrap();
    assert_eq!(made.id.to_string(), id);
    let path = b.ws.tickets_dir().join(format!("{id}.md"));
    let mut ticket = Ticket::read(&path).unwrap();
    ticket.repo = Some("app2".into());
    ticket.labels = vec![AGENT_READY_LABEL.into()];
    ticket.save(&path).unwrap();
    allow_agent_ready(&b.dirs, &b.ws, &ticket).unwrap();
    let second = started(&b, &id, &fake);

    let suffix = &workspace_hash(&b.ws)[..8];
    assert_eq!(second.1, format!("{}-{suffix}", first.1));
}

fn child(e: &Env, parent: &str) -> String {
    let parent = TicketId::parse(parent).unwrap();
    let made = create_ticket(&e.ws, "below", Some(&parent)).unwrap();
    made.id.to_string()
}

#[test]
fn the_queue_takes_an_unlabelled_descendant_and_not_its_parent() {
    let e = Env::new();
    let top = e.ticket("Top");
    let middle = child(&e, &top);
    let leaf = child(&e, &middle);
    let read = queue::read(&e.ws, &e.dirs, &e.settings, &BTreeMap::new()).unwrap();
    let ready: Vec<&str> = read.ready.iter().map(|c| c.ticket.as_str()).collect();
    assert_eq!((leaf.as_str(), ready), ("kiln-1.1.1", vec!["kiln-1.1.1"]));
}

#[test]
fn taking_the_label_off_the_parent_starts_nothing_new() {
    let e = Env::new();
    let top = e.ticket("Top");
    let running = child(&e, &top);
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    director.tick(&e.settings).unwrap();
    assert!(director.busy());

    let path = e.ws.tickets_dir().join(format!("{top}.md"));
    let mut ticket = Ticket::read(&path).unwrap();
    ticket.labels.clear();
    ticket.save(&path).unwrap();
    let later = child(&e, &top);
    director.tick(&e.settings).unwrap();
    fake.hang.store(false, Ordering::SeqCst);
    e.until(&mut director, |d| !d.busy());
    for _ in 0..5 {
        director.tick(&e.settings).unwrap();
    }
    let jobs = fake.jobs.lock().unwrap().clone();
    assert_eq!(jobs, [(running.clone(), Job::Build, false)]);
    let runs = e.state().runs;
    assert_eq!(runs[&running].todo, Todo::Check);
    assert!(!runs[&running].running && !runs[&running].stopped);
    assert_eq!(later, "kiln-1.2");
    assert!(!runs.contains_key(&later), "{runs:?}");
}

#[test]
fn a_sub_ticket_switched_off_while_running_starts_no_further_step() {
    let e = Env::new();
    let top = e.ticket("Top");
    let running = child(&e, &top);
    let below = child(&e, &running);
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    e.until(&mut director, |_| !fake.jobs.lock().unwrap().is_empty());
    assert!(director.busy());
    let jobs = fake.jobs.lock().unwrap().clone();
    assert_eq!(jobs, [(below.clone(), Job::Build, false)]);

    let path = e.ws.tickets_dir().join(format!("{running}.md"));
    let ticket = Ticket::read(&path).unwrap();
    switch_agent_ready(&e.dirs, &e.ws, &ticket, false).unwrap();
    let later = child(&e, &running);
    director.tick(&e.settings).unwrap();
    fake.hang.store(false, Ordering::SeqCst);
    e.until(&mut director, |d| !d.busy());
    for _ in 0..5 {
        director.tick(&e.settings).unwrap();
    }
    let jobs = fake.jobs.lock().unwrap().clone();
    assert_eq!(jobs, [(below.clone(), Job::Build, false)]);
    let runs = e.state().runs;
    assert_eq!(runs[&below].todo, Todo::Check);
    assert!(!runs[&below].running && !runs[&below].stopped);
    assert!(!runs.contains_key(&later), "{runs:?}");
    let read = queue::read(&e.ws, &e.dirs, &e.settings, &BTreeMap::new()).unwrap();
    assert!(read.ready.is_empty(), "{:?}", read.ready.len());
}

#[test]
fn a_branch_another_workspace_holds_gets_a_suffix_under_another_repository_name() {
    let a = Env::new();
    let id = a.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang.store(true, Ordering::SeqCst);
    let first = started(&a, &id, &fake);
    let mut b = a.other();
    b.settings.repos[0].name = "renamed".into();
    assert_eq!(b.ticket("One"), id);
    let path = b.ws.tickets_dir().join(format!("{id}.md"));
    let mut ticket = Ticket::read(&path).unwrap();
    b.settings.save_to(&b.dirs).unwrap();
    ticket.repo = Some("renamed".into());
    ticket.save(&path).unwrap();
    allow_agent_ready(&b.dirs, &b.ws, &ticket).unwrap();

    let second = started(&b, &id, &fake);
    let suffix = &workspace_hash(&b.ws)[..8];
    assert_eq!(second.1, format!("{}-{suffix}", first.1));
}

/// ADR-0031: a conversation is only ever used with the account it was made on.
#[test]
fn a_run_made_on_the_removed_first_account_waits_for_it() {
    let mut e = Env::new();
    let id = e.ticket("One");
    let fake = Arc::new(Fake::default());
    fake.hang_checks.store(true, Ordering::SeqCst);
    fake.finds.store(true, Ordering::SeqCst);
    let mut director = e.director(&fake);
    e.until(&mut director, |d| {
        d.state()
            .runs
            .get(&id)
            .is_some_and(|r| r.todo == Todo::Check)
    });
    e.settings.first_account_removed = true;
    e.settings.accounts = vec![Account {
        id: "work".into(),
        ..Account::default()
    }];
    e.settings.save_to(&e.dirs).unwrap();
    fake.hang_checks.store(false, Ordering::SeqCst);
    e.until(&mut director, |d| {
        !d.busy() && !d.state().runs[&id].cards.is_empty()
    });
    let run = director.state().runs[&id].clone();
    assert_eq!((run.todo, run.account), (Todo::Review, None));
    assert_eq!(fake.jobs.lock().unwrap().len(), 1, "only the build ran");
    let store = CardStore::new(e.dirs.cards_file());
    let card = store.load().unwrap().find(&run.cards[0]).unwrap().clone();
    assert!(
        format!("{card:?}").contains("add the main account"),
        "{card:?}"
    );

    e.settings.first_account_removed = false;
    e.settings.save_to(&e.dirs).unwrap();
    store
        .append_resolved(&card.id, "yes", OffsetDateTime::now_utc())
        .unwrap();
    e.until(&mut director, |d| all_at(d, Todo::OpenPr));
    let jobs = fake.jobs.lock().unwrap().clone();
    assert!(jobs.iter().any(|j| j.1 == Job::Fix(1) && j.2), "{jobs:?}");
    let accounts = fake.accounts.lock().unwrap().clone();
    assert!(accounts.iter().all(Option::is_none), "{accounts:?}");
}
