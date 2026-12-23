//! Reviews end to end: a real git repository and Sessions, the runner in a background terminal
//! (this test binary re-runs itself as the runner and as the fake reviewer), cards and the log.
#![allow(clippy::unwrap_used)]

mod common;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use common::Env;
use kiln_core::Settings;
use kiln_core::cards::{CardKind, CardStore};
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::git;
use kiln_core::index::Index;
use kiln_core::review::exec::{ENV_JOB, exec_main};
use kiln_core::review::store::{Scope, Started};
use kiln_core::review::{
    Env as ReviewEnv, Launcher, ReviewStore, Status, fake, review, session_request, ticket_requests,
};
use kiln_core::session::{Binding, StartOptions, prepare_session_opts};
use kiln_core::settings::ReviewerCli;
use kiln_core::terminal::TerminalService;
use time::OffsetDateTime;

fn env_pairs() -> &'static Vec<(OsString, OsString)> {
    static CFG: OnceLock<Vec<(OsString, OsString)>> = OnceLock::new();
    CFG.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        let cfg = dir.join("gitconfig");
        fs::write(
            &cfg,
            "[user]\n\tname = Test\n\temail = test@example.test\n[init]\n\tdefaultBranch = main\n\
             [commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n",
        )
        .unwrap();
        let env = vec![
            (OsString::from("GIT_CONFIG_GLOBAL"), cfg.into_os_string()),
            (OsString::from("GIT_CONFIG_NOSYSTEM"), "1".into()),
        ];
        git::set_extra_env(env.clone());
        env
    })
}

fn g(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .envs(env_pairs().iter().map(|(k, v)| (k, v)))
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
}

fn repo(tmp: &Path, name: &str) -> PathBuf {
    let dir = tmp.join(name);
    fs::create_dir_all(&dir).unwrap();
    g(&dir, &["init", "-q"]);
    fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    g(&dir, &["add", "-A"]);
    g(&dir, &["commit", "-q", "-m", "init"]);
    dir
}

/// Run as the reviewer's runner: the terminal starts this binary with `KILN_REVIEW_JOB` set.
#[test]
fn exec_entry() {
    if std::env::var_os(ENV_JOB).is_some() {
        std::process::exit(exec_main());
    }
}

/// Run as the fake reviewer: `--exact fake_reviewer_entry KILNFAKE <format> [key=value]...`.
#[test]
fn fake_reviewer_entry() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "KILNFAKE") {
        std::process::exit(fake::run(&args[i + 1..]));
    }
}

struct World {
    env: Env,
    tmp: tempfile::TempDir,
    repo: PathBuf,
    index: Index,
}

fn world() -> World {
    env_pairs();
    let env = Env::new();
    let tmp = tempfile::tempdir().unwrap();
    let repo = repo(tmp.path(), "proj");
    env.write(
        "kiln-7.md",
        &common::ticket_text("kiln-7", "In Progress", "2026-01-01T00:00:00Z", ""),
    );
    let index = Index::open(&env.ws, &env.dirs).unwrap();
    World {
        env,
        tmp,
        repo,
        index,
    }
}

impl World {
    /// A finished Ticket Session that changed two files.
    fn session(&mut self) -> String {
        let p = prepare_session_opts(
            &self.env.ws,
            &self.env.dirs,
            &Settings {
                agent_command: "agent-x".into(),
                ..Settings::default()
            },
            Path::new("kiln-hook"),
            Binding::Ticket("kiln-7".into()),
            &self.repo,
            &StartOptions::default(),
        )
        .unwrap();
        let id = p.id.to_string();
        fs::write(self.repo.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        fs::write(self.repo.join("new.txt"), "new\n").unwrap();
        let line = kiln_line(
            &id,
            OffsetDateTime::now_utc(),
            &KilnEvent::TerminalExited { code: Some(0) },
        );
        append_line(
            &self.env.dirs.events_dir().join(format!("{id}.jsonl")),
            &line,
        )
        .unwrap();
        self.index.sync().unwrap();
        self.index.sync_sessions(&self.env.dirs, &[]).unwrap();
        id
    }

    fn review_env(&self, reviewer: ReviewerCli, command: String, timeout: u64) -> ReviewEnv {
        let exe = std::env::current_exe().unwrap();
        ReviewEnv {
            dirs: self.env.dirs.clone(),
            settings: Settings {
                reviewer_cli: reviewer,
                reviewer_command: Some(command),
                review_timeout_secs: timeout,
                ..Settings::default()
            },
            service: TerminalService::new(),
            launcher: Launcher {
                program: exe.to_string_lossy().into_owned(),
                args: ["--exact", "exec_entry", "--nocapture"]
                    .map(String::from)
                    .to_vec(),
            },
        }
    }
}

fn fake_command(format: &str, extra: &str) -> String {
    let exe = std::env::current_exe().unwrap();
    format!(
        "\"{}\" --exact fake_reviewer_entry --nocapture KILNFAKE {format} {extra}",
        exe.display()
    )
}

#[test]
fn codex_findings_become_two_decision_cards_and_the_log_records_the_run() {
    let mut w = world();
    let session = w.session();
    let req = session_request(&w.index, &w.env.ws, &session).unwrap();
    assert_eq!(req.diff.files.len(), 2);
    assert_eq!(req.ticket.as_deref(), Some("kiln-7"));
    assert!(req.ticket_text.is_some());
    let renv = w.review_env(ReviewerCli::Codex, fake_command("codex", "canned=two"), 60);
    let out = review(&renv, &req).unwrap();
    assert_eq!(out.status, Status::Ok, "{:?}", out.error);
    assert_eq!(out.findings, 2);
    assert_eq!(out.cards.len(), 2);
    assert!(out.dir.join("prompt.md").is_file());
    let prompt = fs::read_to_string(out.dir.join("prompt.md")).unwrap();
    assert!(prompt.contains("Ticket title: Ticket kiln-7"));
    assert!(prompt.contains("## new.txt"));

    let log = CardStore::new(w.env.dirs.cards_file()).load().unwrap();
    let open: Vec<_> = log.open().collect();
    assert_eq!(open.len(), 2);
    assert!(open.iter().all(|c| c.kind == CardKind::Decision));
    assert!(open[0].title.starts_with("Fix this high finding in "));
    assert_eq!(open[0].answer.as_deref(), Some("Unchecked index can panic"));
    assert_eq!(open[0].ticket.as_deref(), Some("kiln-7"));
    assert_eq!(
        open[0].session.as_ref().map(|s| s.as_str()),
        Some(session.as_str())
    );

    let runs = ReviewStore::new(w.env.dirs.reviews_file()).load().unwrap();
    assert_eq!(runs.len(), 1);
    let (s, f) = (&runs[0].started, runs[0].finished.as_ref().unwrap());
    assert_eq!(
        (s.reviewer.as_str(), s.prompt_version.as_str()),
        ("codex", "v1")
    );
    assert_eq!((s.scope, s.files), (Scope::Session, 2));
    assert_eq!(s.from, req.diff.from);
    assert_eq!(
        (f.status, f.exit, f.findings, f.cards),
        (Status::Ok, Some(0), 2, 2)
    );
    assert_eq!(f.source.as_deref(), Some("jsonl"));

    // The same findings again are not raised twice.
    let out = review(&renv, &req).unwrap();
    assert_eq!(out.findings, 2);
    assert!(out.cards.is_empty());
    assert_eq!(
        CardStore::new(w.env.dirs.cards_file())
            .load()
            .unwrap()
            .open()
            .count(),
        2
    );
}

#[test]
fn the_output_file_and_copilot_stdout_are_read() {
    let mut w = world();
    let session = w.session();
    let req = session_request(&w.index, &w.env.ws, &session).unwrap();
    let out_file = w.tmp.path().join("last message.txt");
    let cmd = fake_command(
        "codex",
        &format!("canned=two out=\"{}\"", out_file.display()),
    );
    let out = review(&w.review_env(ReviewerCli::Codex, cmd, 60), &req).unwrap();
    assert_eq!(out.status, Status::Ok, "{:?}", out.error);
    assert!(out_file.is_file());

    let mut w2 = world();
    let session = w2.session();
    let req = session_request(&w2.index, &w2.env.ws, &session).unwrap();
    let out = review(
        &w2.review_env(
            ReviewerCli::Copilot,
            fake_command("copilot", "canned=two"),
            60,
        ),
        &req,
    )
    .unwrap();
    assert_eq!(
        (out.status, out.cards.len()),
        (Status::Ok, 2),
        "{:?}",
        out.error
    );
    let runs = ReviewStore::new(w2.env.dirs.reviews_file()).load().unwrap();
    assert_eq!(runs[0].started.reviewer, "copilot");
    assert_eq!(
        runs[0].finished.as_ref().unwrap().source.as_deref(),
        Some("stdout")
    );
}

#[test]
fn invalid_output_zero_findings_and_failures_raise_info_cards() {
    let mut w = world();
    let session = w.session();
    let req = session_request(&w.index, &w.env.ws, &session).unwrap();
    for (canned, status, title) in [
        (
            "invalid",
            Status::Invalid,
            "Review produced no valid findings",
        ),
        ("none", Status::Ok, "Review: no findings"),
        ("fail", Status::Failed, "Review failed"),
    ] {
        let cmd = fake_command("codex", &format!("canned={canned}"));
        let out = review(&w.review_env(ReviewerCli::Codex, cmd, 60), &req).unwrap();
        assert_eq!(out.status, status, "{canned}: {:?}", out.error);
        assert_eq!(out.cards.len(), 1);
        assert_eq!(out.cards[0].kind, CardKind::Info);
        assert_eq!(out.cards[0].title, title);
    }
    let log = CardStore::new(w.env.dirs.cards_file()).load().unwrap();
    let invalid = log
        .cards
        .iter()
        .find(|c| c.title.starts_with("Review produced"))
        .unwrap();
    assert!(invalid.body_md.contains("could not produce the JSON"));
}

#[test]
fn a_reviewer_that_takes_too_long_is_killed_and_recorded_as_failed() {
    let mut w = world();
    let session = w.session();
    let req = session_request(&w.index, &w.env.ws, &session).unwrap();
    let renv = w.review_env(ReviewerCli::Codex, fake_command("codex", "canned=slow"), 2);
    let t = Instant::now();
    let out = review(&renv, &req).unwrap();
    assert!(t.elapsed() < Duration::from_secs(60));
    assert_eq!(out.status, Status::Timeout);
    assert_eq!(out.cards[0].title, "Review timed out");
    let runs = ReviewStore::new(w.env.dirs.reviews_file()).load().unwrap();
    let f = runs[0].finished.as_ref().unwrap();
    assert_eq!(f.status, Status::Timeout);
    assert!(f.error.as_deref().unwrap().contains("timed out"));
    // The terminal is dead.
    let terminal = renv.service.get(out.terminal.unwrap()).unwrap();
    assert!(terminal.wait_exit(Duration::from_secs(10)).is_some());
}

#[test]
fn one_review_at_a_time_per_ticket_and_no_reviewer_means_no_review() {
    let mut w = world();
    let session = w.session();
    let req = session_request(&w.index, &w.env.ws, &session).unwrap();
    let renv = w.review_env(ReviewerCli::Codex, fake_command("codex", "canned=none"), 60);
    ReviewStore::new(w.env.dirs.reviews_file())
        .append_started(&Started {
            id: "running-one".into(),
            reviewer: "codex".into(),
            prompt_version: "v1".into(),
            scope: Scope::Ticket,
            ticket: Some("kiln-7".into()),
            session: None,
            workspace: req.workspace.clone(),
            repo: req.diff.repo.clone(),
            from: "a".into(),
            to: "b".into(),
            files: 1,
            omitted: 0,
            pid: std::process::id(),
            terminal: None,
            dir: String::new(),
            at: OffsetDateTime::now_utc(),
        })
        .unwrap();
    let err = review(&renv, &req).unwrap_err().to_string();
    assert!(err.contains("already running"), "{err}");

    let mut off = renv.clone();
    off.settings.reviewer_cli = ReviewerCli::None;
    let err = review(&off, &req).unwrap_err().to_string();
    assert!(err.contains("no reviewer"), "{err}");
}

#[test]
fn ticket_requests_cover_each_repository_and_empty_diffs_are_refused() {
    let mut w = world();
    let session = w.session();
    let reqs = ticket_requests(&w.index, &w.env.ws, "KILN-7").unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].scope, Scope::Ticket);
    assert_eq!(reqs[0].session, None);
    assert!(reqs[0].cwd.ends_with("proj"));
    let _ = session;
    assert!(ticket_requests(&w.index, &w.env.ws, "kiln-99").is_err());
}

// ---- process cleanup ----

fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
    }
    #[cfg(not(windows))]
    {
        // `ps` prints nothing for a gone process; a zombie (unreaped, e.g. no init) is dead too.
        let out = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&out.stdout);
        let stat = stat.trim();
        !stat.is_empty() && !stat.starts_with('Z')
    }
}

fn wait_until(limit: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < limit {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    ok()
}

fn read_pid(file: &Path) -> Option<u32> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

#[test]
fn a_timeout_kills_the_reviewers_grandchild() {
    let mut w = world();
    let session = w.session();
    let req = session_request(&w.index, &w.env.ws, &session).unwrap();
    let pidfile = w.tmp.path().join("grandchild.pid");
    let cmd = fake_command(
        "codex",
        &format!("canned=tree \"pidfile={}\"", pidfile.display()),
    );
    let renv = w.review_env(ReviewerCli::Codex, cmd, 2);
    let out = review(&renv, &req).unwrap();
    assert_eq!(out.status, Status::Timeout);
    let pid = read_pid(&pidfile).expect("the fake reviewer started a grandchild");
    assert!(
        wait_until(Duration::from_secs(15), || !process_alive(pid)),
        "grandchild {pid} survived the timeout"
    );
}

#[test]
fn closing_the_review_terminal_cancels_and_kills_the_reviewers_tree() {
    let mut w = world();
    let session = w.session();
    let req = session_request(&w.index, &w.env.ws, &session).unwrap();
    let pidfile = w.tmp.path().join("grandchild.pid");
    let cmd = fake_command(
        "codex",
        &format!("canned=tree \"pidfile={}\"", pidfile.display()),
    );
    let renv = w.review_env(ReviewerCli::Codex, cmd, 120);
    let thread_env = renv.clone();
    let worker = std::thread::spawn(move || review(&thread_env, &req));
    assert!(
        wait_until(Duration::from_secs(60), || read_pid(&pidfile).is_some()),
        "the reviewer never started its grandchild"
    );
    let pid = read_pid(&pidfile).unwrap();
    assert!(process_alive(pid));
    renv.service.close_all();
    let out = worker.join().unwrap().unwrap();
    assert_eq!(out.status, Status::Failed);
    assert!(out.error.as_deref().unwrap().contains("cancelled"));
    assert!(
        wait_until(Duration::from_secs(15), || !process_alive(pid)),
        "grandchild {pid} survived the cancel"
    );
    let runs = ReviewStore::new(w.env.dirs.reviews_file()).load().unwrap();
    let f = runs[0]
        .finished
        .as_ref()
        .expect("a cancelled run is finished, not running");
    assert_eq!(f.status, Status::Failed);
}
