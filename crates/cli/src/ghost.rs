//! `kiln ghost` and `kiln stage` (ADR-0021).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::ghost::director::{
    Action, Director, Programs, State, directed, load_runs, load_state_of, read_ghost_log,
    request_start, request_stop, start_pending, take_back_stop, take_start_requests,
};
use kiln_core::ghost::pr_of;
use kiln_core::github::GhCli;
use kiln_core::index::Index;
use kiln_core::session::{default_hook_path, workspace_key_of};
use kiln_core::settings::Settings;
use kiln_core::ticket::{Ticket, is_agent_ready};
use kiln_core::{Dirs, Workspace};
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::tickets::resolve_workspace;

const TICK: Duration = Duration::from_secs(1);
const HAND_OVER: Duration = Duration::from_secs(5);

#[derive(Subcommand)]
pub enum GhostCmd {
    /// Every Ghost run and its stage.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Direct the Ghosts in this process until nothing is left to do.
    Start {
        /// Also let this Ticket's stopped or failed run go on; without it, every stopped run.
        ticket: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Ask the director to stop one Ticket's Ghost, or all of them.
    Stop {
        ticket: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// What the director did.
    Log {
        ticket: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum StageArg {
    Implementing,
}

fn session() -> Option<String> {
    std::env::var("KILN_SESSION").ok().filter(|v| !v.is_empty())
}

/// `kiln stage`: a Ghost says that it changes code now.
pub fn stage(dirs: &Dirs, _stage: StageArg) -> Result<()> {
    let Some(id) = session() else {
        bail!("KILN_SESSION is not set: `kiln stage` only works inside a Session of Kiln");
    };
    let log = dirs.events_dir().join(format!("{id}.jsonl"));
    if id.contains(['/', '\\', '.']) || !log.is_file() {
        bail!("there is no Session {id:?}");
    }
    let line = kiln_line(&id, OffsetDateTime::now_utc(), &KilnEvent::GhostStage);
    append_line(&log, &line)?;
    Ok(())
}

fn print_rows(rows: &[Value], json: bool, keys: &[&str]) {
    if json {
        println!("{}", json!(rows));
        return;
    }
    for row in rows {
        let line: Vec<&str> = keys.iter().filter_map(|k| row[*k].as_str()).collect();
        println!("{}", line.join("  "));
    }
}

pub fn run(workspace: Option<PathBuf>, dirs: &Dirs, command: GhostCmd) -> Result<()> {
    match command {
        GhostCmd::List { json } => {
            let mut by_workspace = BTreeMap::<String, State>::new();
            for run in load_runs(dirs)? {
                let state = by_workspace.entry(run.workspace.clone()).or_default();
                state.runs.insert(run.ticket.clone(), run);
            }
            let rows: Vec<Value> = by_workspace
                .values()
                .flat_map(|state| {
                    state.runs.values().map(move |r| {
                        json!({
                            "workspace": shown(&r.workspace),
                            "ticket": r.ticket,
                            "stage": r.stage().name(),
                            "label": r.stage().label(),
                            "running": r.running,
                            "stopped": r.stopped,
                            "cards": r.cards,
                            "pr": pr_of(state, r).map(|(_, url)| url),
                            "tokens": r.tokens,
                        })
                    })
                })
                .collect();
            let keys: &[&str] = if by_workspace.len() > 1 {
                &["ticket", "label", "pr", "workspace"]
            } else {
                &["ticket", "label", "pr"]
            };
            print_rows(&rows, json, keys);
        }
        GhostCmd::Start { ticket, json } => {
            if session().is_some() {
                bail!("only the user starts Ghosts, not an agent in a Session");
            }
            start(workspace, dirs, ticket.as_deref(), json)?;
        }
        GhostCmd::Stop { ticket, json } => {
            if session().is_some() {
                bail!("only the user stops Ghosts, not an agent in a Session");
            }
            let what = ticket.as_deref().unwrap_or("*");
            match &ticket {
                Some(t) => stop_one(workspace, dirs, t)?,
                None => request_stop(dirs, None, what)?,
            }
            if json {
                println!("{}", json!({ "stop": what }));
            } else {
                println!("asked to stop {what}");
            }
        }
        GhostCmd::Log { ticket, json } => {
            let rows: Vec<Value> = read_ghost_log(dirs)
                .into_iter()
                .filter(|l| ticket.as_deref().is_none_or(|t| l["ticket"] == t))
                .collect();
            print_rows(&rows, json, &["ts", "ticket", "stage", "note"]);
        }
    }
    Ok(())
}

fn shown(key: &str) -> String {
    match key.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => key.strip_prefix(r"\\?\").unwrap_or(key).to_owned(),
    }
}

fn stop_one(workspace: Option<PathBuf>, dirs: &Dirs, ticket: &str) -> Result<()> {
    let ws = resolve_workspace(workspace, &Settings::load_from(dirs)?)?;
    let (own, elsewhere) = load_state_of(dirs, &ws)?;
    if own.runs.contains_key(ticket) {
        return Ok(request_stop(dirs, Some(&ws), ticket)?);
    }
    let others: Vec<&str> = elsewhere
        .iter()
        .filter(|r| r.ticket == ticket)
        .map(|r| r.workspace.as_str())
        .collect();
    match others[..] {
        [] => bail!("there is no Ghost run for {ticket:?}"),
        [other] => request_stop(dirs, Some(&Workspace::open(other)?), ticket)?,
        _ => bail!(
            "{ticket:?} has Ghost runs in several Workspaces: {}",
            others
                .iter()
                .map(|key| shown(key))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
    Ok(())
}

fn start(workspace: Option<PathBuf>, dirs: &Dirs, ticket: Option<&str>, json: bool) -> Result<()> {
    let settings = Settings::load_from(dirs)?;
    if !settings.ghosts.on {
        bail!("Ghosts are off: set `on = true` under `[ghosts]` in the settings file");
    }
    let ws = resolve_workspace(workspace, &settings)?;
    if let Some(t) = ticket {
        allowed(&ws, dirs, t)?;
    }
    if let Some(key) = directed(dirs) {
        if key != workspace_key_of(&ws) {
            bail!("Kiln is directing the Ghosts of {}", shown(&key));
        }
        return hand_over(&ws, dirs, ticket, json);
    }
    let programs = Programs {
        ws: ws.clone(),
        dirs: dirs.clone(),
        hook: default_hook_path()?,
    };
    // Before any step starts, so that none is left behind.
    let end = end_requested()?;
    let mut director = Director::new(ws.clone(), dirs.clone(), Arc::new(programs))?
        .with_github(Arc::new(GhCli::default()));
    take_back_stop(&ws, dirs, &settings, ticket)?;
    director.restart(ticket)?;
    drive(&mut director, &ws, dirs, &end, json)
}

fn allowed(ws: &Workspace, dirs: &Dirs, ticket: &str) -> Result<()> {
    let mut index = Index::open(ws, dirs)?;
    index.sync()?;
    let file = Ticket::read(&index.resolve(ticket)?.path)?;
    if !is_agent_ready(dirs, ws, &file) {
        bail!("{ticket} is not allowed for Ghosts");
    }
    Ok(())
}

fn hand_over(ws: &Workspace, dirs: &Dirs, ticket: Option<&str>, json: bool) -> Result<()> {
    request_start(dirs, ws, ticket)?;
    let asked = Instant::now();
    while start_pending(dirs, ws) && asked.elapsed() < HAND_OVER {
        if directed(dirs).is_none() && !take_start_requests(dirs, ws)?.is_empty() {
            bail!("the director ended before it took the start: run `kiln ghost start` again");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let taken = !start_pending(dirs, ws);
    if json {
        println!(
            "{}",
            json!({ "ticket": ticket, "handed_over": true, "taken": taken })
        );
    } else if taken {
        let what = ticket.unwrap_or("all stopped Ghosts");
        println!("Kiln is directing the Ghosts; it has taken the start of {what}.");
    } else {
        println!("Kiln is directing the Ghosts; it has not taken it yet; it starts when it does.");
    }
    Ok(())
}

/// Set when the terminal or the system asks this process to end. Unix only: there a step's
/// processes have their own group and would go on. On Windows they end with this process.
fn end_requested() -> Result<Arc<AtomicBool>> {
    let flag = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
        for signal in [SIGINT, SIGTERM, SIGHUP] {
            signal_hook::flag::register(signal, Arc::clone(&flag))?;
        }
    }
    Ok(flag)
}

/// Ticks until nothing is left to do, or ends the running steps when `end` is set.
fn drive(
    director: &mut Director,
    ws: &Workspace,
    dirs: &Dirs,
    end: &AtomicBool,
    json: bool,
) -> Result<()> {
    let mut shown = read_ghost_log(dirs).len();
    let mut print_new = || {
        let log = read_ghost_log(dirs);
        if log.len() > shown {
            print_rows(&log[shown..], json, &["ts", "ticket", "stage", "note"]);
            shown = log.len();
        }
    };
    loop {
        if end.load(Ordering::SeqCst) {
            director.shutdown()?;
            print_new();
            bail!("interrupted: the runs go on at the next `kiln ghost start`");
        }
        // Read again, so that a change in Settings counts for the next step.
        let settings = Settings::load_from(dirs)?;
        for wish in take_start_requests(dirs, ws)? {
            if let Err(e) = take_wish(director, ws, dirs, &settings, wish.as_deref()) {
                eprintln!("kiln: {e:#}");
            }
        }
        let actions = director.tick(&settings)?;
        print_new();
        if finished(director, ws, dirs, &settings, &actions) {
            return Ok(());
        }
        std::thread::sleep(TICK);
    }
}

fn take_wish(
    director: &mut Director,
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    ticket: Option<&str>,
) -> Result<()> {
    if let Some(t) = ticket {
        allowed(ws, dirs, t)?;
    }
    take_back_stop(ws, dirs, settings, ticket)?;
    Ok(director.restart(ticket)?)
}

fn finished(
    director: &Director,
    ws: &Workspace,
    dirs: &Dirs,
    settings: &Settings,
    actions: &[Action],
) -> bool {
    let pr_only = actions
        .iter()
        .all(|a| matches!(a, Action::OpenPr(_) | Action::Watch(_)));
    !director.busy() && pr_only && !director.waiting(settings) && !start_pending(dirs, ws)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::path::Path;

    use kiln_core::Workspace;
    use kiln_core::ghost::director::Runner;
    use kiln_core::ghost::run::{Outcome, Step, StepResult};
    use kiln_core::session::SessionId;
    use kiln_core::settings::Repo;
    use kiln_core::ticket::{AGENT_READY_LABEL, allow_agent_ready, create_ticket};

    use super::*;

    /// A step that asks this process to end, and returns only when told to stop.
    struct Interrupted(Arc<AtomicBool>);

    impl Runner for Interrupted {
        fn step(
            &self,
            _: &Settings,
            step: &Step,
            stop: &AtomicBool,
        ) -> kiln_core::Result<StepResult> {
            self.0.store(true, Ordering::SeqCst);
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(StepResult {
                session: step.id.clone().unwrap_or_else(SessionId::generate),
                conversation: String::new(),
                ran: false,
                outcome: Outcome::Stopped,
                first_request_tokens: None,
                output_tokens: None,
            })
        }

        fn checks(
            &self,
            _: &Path,
            _: &[String],
            _: &AtomicBool,
        ) -> kiln_core::Result<Option<String>> {
            Ok(None)
        }
    }

    #[test]
    fn a_workspace_key_is_shown_without_its_windows_prefix() {
        assert_eq!(shown(r"\\?\C:\work\ws"), r"C:\work\ws");
        assert_eq!(shown(r"\\?\UNC\host\ws"), r"\\host\ws");
        assert_eq!(shown("/home/a/ws"), "/home/a/ws");
    }

    fn allowed_ticket(tmp: &Path) -> (Workspace, Dirs, String) {
        let ws = Workspace::init(tmp.join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.join("config"), tmp.join("data"));
        let repo = tmp.join("app");
        std::fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init", "-q"][..],
            &["commit", "-qm", "start", "--allow-empty"],
        ] {
            let ok = std::process::Command::new("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.test"])
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }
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
        let made = create_ticket(&ws, "One", None).unwrap();
        let path = ws.tickets_dir().join(format!("{}.md", made.id));
        let mut ticket = Ticket::read(&path).unwrap();
        ticket.repo = Some("app".into());
        ticket.labels = vec![AGENT_READY_LABEL.into()];
        ticket.save(&path).unwrap();
        allow_agent_ready(&dirs, &ws, &ticket).unwrap();
        let id = ticket.id.to_string();
        (ws, dirs, id)
    }

    fn idle_director(ws: &Workspace, dirs: &Dirs) -> Director {
        let runner = Arc::new(Interrupted(Arc::default()));
        Director::new(ws.clone(), dirs.clone(), runner).unwrap()
    }

    #[test]
    fn start_beside_a_director_hands_the_wish_over() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, dirs, id) = allowed_ticket(tmp.path());
        let _director = idle_director(&ws, &dirs);
        let root = Some(ws.root().to_path_buf());
        start(root, &dirs, Some(&id), true).unwrap();
        assert_eq!(take_start_requests(&dirs, &ws).unwrap(), [Some(id)]);
    }

    #[test]
    fn start_beside_a_director_of_another_workspace_says_so() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, dirs, id) = allowed_ticket(tmp.path());
        let other = Workspace::init(tmp.path().join("other"), "kiln").unwrap();
        let _director = idle_director(&other, &dirs);
        let root = Some(ws.root().to_path_buf());
        let error = start(root, &dirs, Some(&id), true).unwrap_err().to_string();
        assert!(error.contains("is directing the Ghosts of"), "{error}");
        assert!(error.contains(&shown(&workspace_key_of(&other))), "{error}");
        assert!(!error.contains(r"\\?\"), "{error}");
        assert!(!start_pending(&dirs, &ws) && !start_pending(&dirs, &other));
    }

    #[test]
    fn start_refuses_a_ticket_with_a_run_and_no_approval() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, dirs, id) = allowed_ticket(tmp.path());
        let runs = dirs.usage_file().with_file_name("ghosts.json");
        std::fs::create_dir_all(runs.parent().unwrap()).unwrap();
        let run = json!({ "ticket": id, "todo": "build" });
        std::fs::write(runs, json!({ "v": 2, "runs": [run] }).to_string()).unwrap();
        kiln_core::ticket::revoke_agent_ready(&dirs, &ws, &id).unwrap();
        let _director = idle_director(&ws, &dirs);
        let root = Some(ws.root().to_path_buf());
        let error = start(root, &dirs, Some(&id), true).unwrap_err().to_string();
        assert_eq!(error, format!("{id} is not allowed for Ghosts"));
        assert!(!start_pending(&dirs, &ws));
    }

    #[test]
    fn start_says_so_when_the_director_ends_before_taking_the_wish() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, dirs, id) = allowed_ticket(tmp.path());
        let director = idle_director(&ws, &dirs);
        let root = Some(ws.root().to_path_buf());
        let asking = {
            let dirs = dirs.clone();
            std::thread::spawn(move || start(root, &dirs, Some(&id), true))
        };
        while !start_pending(&dirs, &ws) {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(director);
        let error = asking.join().unwrap().unwrap_err().to_string();
        assert!(
            error.contains("ended before it took the start"),
            "{error}"
        );
        assert!(!start_pending(&dirs, &ws));
    }

    #[test]
    fn a_wish_that_fails_leaves_the_director_running() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, dirs, id) = allowed_ticket(tmp.path());
        let mut director = idle_director(&ws, &dirs);
        request_stop(&dirs, None, "*").unwrap();
        request_start(&dirs, &ws, Some(&id)).unwrap();
        let runs = dirs.usage_file().with_file_name("ghosts.json");
        std::fs::write(runs, r#"{"v":99}"#).unwrap();
        drive(&mut director, &ws, &dirs, &AtomicBool::new(false), true).unwrap();
        assert!(!start_pending(&dirs, &ws));
    }

    #[test]
    fn a_director_with_a_wish_left_is_not_finished() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        let settings = Settings::default();
        let director = idle_director(&ws, &dirs);
        request_start(&dirs, &ws, None).unwrap();
        assert!(!finished(&director, &ws, &dirs, &settings, &[]));
        take_start_requests(&dirs, &ws).unwrap();
        assert!(finished(&director, &ws, &dirs, &settings, &[]));
    }

    #[test]
    fn being_asked_to_end_stops_the_running_step_and_keeps_the_run() {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, dirs, id) = allowed_ticket(tmp.path());

        let end = Arc::new(AtomicBool::new(false));
        let runner = Arc::new(Interrupted(Arc::clone(&end)));
        let mut director = Director::new(ws.clone(), dirs.clone(), runner).unwrap();
        assert!(drive(&mut director, &ws, &dirs, &end, true).is_err());
        assert!(!director.busy());
        let run = load_state_of(&dirs, &ws).unwrap().0.runs[&id].clone();
        assert!(!run.running && !run.stopped && !run.failed, "{run:?}");

        let stop = GhostCmd::Stop {
            ticket: Some("nope-9".into()),
            json: true,
        };
        assert!(super::run(None, &dirs, stop).is_err(), "an unmatched id");
    }

    #[cfg(unix)]
    #[test]
    fn ctrl_c_asks_to_end() {
        let end = end_requested().unwrap();
        signal_hook::low_level::raise(signal_hook::consts::SIGINT).unwrap();
        assert!(end.load(Ordering::SeqCst));
    }
}
