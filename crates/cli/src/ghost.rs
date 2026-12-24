//! `kiln ghost` and `kiln stage` (ADR-0021).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use kiln_core::Dirs;
use kiln_core::events::{KilnEvent, append_line, kiln_line};
use kiln_core::ghost::director::{
    Action, Director, Programs, load_state, read_ghost_log, request_stop, take_back_stop,
};
use kiln_core::session::default_hook_path;
use kiln_core::settings::Settings;
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::tickets::resolve_workspace;

const TICK: Duration = Duration::from_secs(1);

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
            let rows: Vec<Value> = load_state(dirs)?
                .runs
                .values()
                .map(|r| {
                    json!({
                        "ticket": r.ticket,
                        "stage": r.stage().name(),
                        "label": r.stage().label(),
                        "running": r.running,
                        "stopped": r.stopped,
                        "cards": r.cards,
                        "pr": r.pr,
                        "tokens": r.tokens,
                    })
                })
                .collect();
            print_rows(&rows, json, &["ticket", "label", "pr"]);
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
            request_stop(dirs, what)?;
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

fn start(workspace: Option<PathBuf>, dirs: &Dirs, ticket: Option<&str>, json: bool) -> Result<()> {
    let settings = Settings::load_from(dirs)?;
    if !settings.ghosts.on {
        bail!("Ghosts are off: set `on = true` under `[ghosts]` in the settings file");
    }
    let ws = resolve_workspace(workspace, &settings)?;
    let programs = Programs {
        ws: ws.clone(),
        dirs: dirs.clone(),
        hook: default_hook_path()?,
    };
    let mut director = Director::new(ws, dirs.clone(), Arc::new(programs))?;
    take_back_stop(dirs, ticket)?;
    director.restart(ticket)?;
    let mut shown = read_ghost_log(dirs).len();
    loop {
        // Read again, so that a change in Settings counts for the next step.
        let actions = director.tick(&Settings::load_from(dirs)?)?;
        let log = read_ghost_log(dirs);
        print_rows(&log[shown..], json, &["ts", "ticket", "stage", "note"]);
        shown = log.len();
        if !director.busy() && actions.iter().all(|a| matches!(a, Action::OpenPr(_))) {
            return Ok(());
        }
        std::thread::sleep(TICK);
    }
}
