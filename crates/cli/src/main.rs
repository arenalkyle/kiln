//! `kiln`: CLI for agents and scripts. Every read command takes `--json`.

mod activity;
mod cards;
mod decide;
mod ghost;
mod git;
mod propose;
mod result;
mod retro;
mod review;
mod scripts;
mod search;
mod sessions;
mod tickets;
mod timeline;
mod todo;
mod usage;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use kiln_core::{Dirs, Settings, Workspace};
use serde_json::json;

#[derive(Parser)]
#[command(name = "kiln", version, about = "Kiln command line")]
struct Cli {
    /// Workspace folder. Default: KILN_WORKSPACE, else the nearest folder above the current
    /// directory that has `.kiln/`, else the Workspace path in Settings.
    #[arg(long, global = true)]
    workspace: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Workspace commands.
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCmd,
    },
    /// Settings commands.
    Settings {
        #[command(subcommand)]
        command: SettingsCmd,
    },
    /// Create a Ticket and print its ID.
    Create(tickets::CreateArgs),
    /// List Tickets (Done older than the retention window are hidden unless --all).
    List(tickets::ListArgs),
    /// List Ready Tickets: Not Started with no unfinished blocker.
    Ready {
        #[arg(long)]
        json: bool,
    },
    /// Show one Ticket (ID or unique ID prefix, case-insensitive).
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Change Ticket fields.
    Update(tickets::UpdateArgs),
    /// Append a comment.
    Comment(tickets::CommentArgs),
    /// Mark a Ticket Done with a reason.
    Close(tickets::CloseArgs),
    /// Tick an acceptance criterion of a Ticket (`--undo` unticks it).
    Ac(tickets::AcArgs),
    /// Per-Ticket viewing preferences kept on this machine.
    Ticket {
        #[command(subcommand)]
        command: tickets::TicketCmd,
    },
    /// Your todo list (todo.md in the Workspace); with no subcommand, lists it.
    Todo(todo::TodoArgs),
    /// Ghosts: Sessions without a terminal that work on Tickets.
    Ghost {
        #[command(subcommand)]
        command: ghost::GhostCmd,
    },
    /// Say which stage a Ghost is in (only inside a Session).
    Stage { stage: ghost::StageArg },
    /// Agent Sessions and their event logs.
    Session {
        #[command(subcommand)]
        command: sessions::SessionCmd,
    },
    /// Find past Sessions by their prompts, replies, commands, files or Ticket.
    Search(search::SearchArgs),
    /// Cards: decisions that need your call.
    Cards {
        #[command(subcommand)]
        command: cards::CardsCmd,
    },
    /// Ask the user to decide something: raises a Decision card and returns without waiting.
    Decide(Box<decide::DecideArgs>),
    #[command(about = "Hand in what this Session did, on a result card.")]
    Result(result::ResultArgs),
    /// Propose a Skill, a hook or a Script on a card; only the user saves it.
    Propose(propose::ProposeArgs),
    /// What a Session (or a whole Ticket) changed, from its git snapshots.
    Diff(git::DiffArgs),
    /// What a Session read, edited, created, searched and ran.
    Activity(activity::ActivityArgs),
    /// What happened on a Ticket, over all its Sessions, oldest first.
    Timeline(timeline::TimelineArgs),
    /// Token usage of agent Sessions: today, the current 5-hour window and the last 7 days.
    Usage(usage::UsageArgs),
    /// Review a Session's or a Ticket's diff with the Reviewer CLI; findings become Decision cards.
    Review(review::ReviewArgs),
    /// What finished Sessions cost and what would make the next ones cheaper.
    Retro {
        #[command(subcommand)]
        command: retro::RetroCmd,
    },
    /// Command paths worth saving as Scripts.
    Scripts {
        #[command(subcommand)]
        command: scripts::ScriptsCmd,
    },
    /// Git housekeeping.
    Git {
        #[command(subcommand)]
        command: git::GitCmd,
    },
}

#[derive(Subcommand)]
enum WorkspaceCmd {
    /// Create the Kiln layout in a folder (existing files are left untouched).
    Init {
        path: PathBuf,
        /// ID prefix (ASCII letters and digits, starting with a letter). Default: Settings.
        #[arg(long)]
        prefix: Option<String>,
    },
    /// Show the Workspace (from Settings, or --path).
    Info {
        /// Workspace folder; default is the Workspace path in Settings.
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum SettingsCmd {
    /// Print the effective Settings.
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Print the path of settings.toml.
    Path,
}

fn run(cli: Cli) -> Result<ExitCode> {
    let dirs = Dirs::resolve()?;
    match cli.command {
        Command::Workspace { command } => match command {
            WorkspaceCmd::Init { path, prefix } => {
                let prefix = match prefix {
                    Some(p) => p,
                    None => Settings::load_from(&dirs)?.id_prefix,
                };
                let ws = Workspace::init(&path, &prefix)?;
                println!(
                    "initialized Workspace at {} (prefix {})",
                    ws.root().display(),
                    ws.prefix()
                );
            }
            WorkspaceCmd::Info { path, json } => {
                let path = match path {
                    Some(p) => p,
                    None => Settings::load_from(&dirs)?.workspace_path.context(
                        "no Workspace configured; pass --path or set workspace_path in Settings",
                    )?,
                };
                let ws = Workspace::open(&path)?;
                let missing = ws.missing_layout();
                if json {
                    let v = json!({
                        "path": ws.root(),
                        "prefix": ws.prefix(),
                        "format_version": ws.config().format_version,
                        "layout_ok": missing.is_empty(),
                        "missing": missing,
                    });
                    println!("{}", serde_json::to_string_pretty(&v)?);
                } else {
                    println!("path:    {}", ws.root().display());
                    println!("prefix:  {}", ws.prefix());
                    println!("format:  {}", ws.config().format_version);
                    if missing.is_empty() {
                        println!("layout:  ok");
                    } else {
                        println!("layout:  missing {}", missing.join(", "));
                    }
                }
            }
        },
        Command::Create(_)
        | Command::List(_)
        | Command::Ready { .. }
        | Command::Show { .. }
        | Command::Update(_)
        | Command::Comment(_)
        | Command::Close(_)
        | Command::Ac(_) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            match cli.command {
                Command::Create(a) => tickets::create(&mut session, a)?,
                Command::List(a) => tickets::list(&session, a)?,
                Command::Ready { json } => tickets::ready(&session, json)?,
                Command::Show { id, json } => tickets::show(&session, &id, json)?,
                Command::Update(a) => tickets::update(&mut session, a)?,
                Command::Comment(a) => tickets::comment(&mut session, a)?,
                Command::Close(a) => tickets::close(&mut session, a)?,
                Command::Ac(a) => tickets::ac(&session, a)?,
                _ => {}
            }
        }
        Command::Ticket { command } => {
            let session = tickets::Session::open(cli.workspace, &dirs)?;
            tickets::prefs(&session, &dirs, command)?;
        }
        Command::Todo(args) => {
            let settings = Settings::load_from(&dirs)?;
            let ws = tickets::resolve_workspace(cli.workspace, &settings)?;
            todo::run(&ws, args)?;
        }
        Command::Session { command } => {
            let session = tickets::Session::open(cli.workspace, &dirs)?;
            sessions::run(session, &dirs, command)?;
        }
        Command::Search(args) => {
            let session = tickets::Session::open(cli.workspace, &dirs)?;
            search::run(session, &dirs, args)?;
        }
        Command::Cards { command } => {
            let session = tickets::Session::open(cli.workspace, &dirs)?;
            cards::run(session, &dirs, command)?;
        }
        Command::Decide(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            return decide::run(&mut session, &dirs, *args);
        }
        Command::Result(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            return result::run(&mut session, &dirs, args);
        }
        Command::Ghost { command } => ghost::run(cli.workspace, &dirs, command)?,
        Command::Stage { stage } => ghost::stage(&dirs, stage)?,
        Command::Propose(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            return propose::run(&mut session, &dirs, args);
        }
        Command::Diff(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            git::diff(&mut session, &dirs, args)?;
        }
        Command::Activity(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            activity::run(&mut session, &dirs, args)?;
        }
        Command::Timeline(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            timeline::run(&mut session, &dirs, args)?;
        }
        Command::Usage(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            usage::run(&mut session, &dirs, args)?;
        }
        Command::Review(args) => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            review::run(&mut session, &dirs, args)?;
        }
        Command::Retro { command } => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            retro::run(&mut session, &dirs, command)?;
        }
        Command::Scripts { command } => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            scripts::run(&mut session, &dirs, command)?;
        }
        Command::Git { command } => {
            let mut session = tickets::Session::open(cli.workspace, &dirs)?;
            git::git(&mut session, &dirs, command)?;
        }
        Command::Settings { command } => match command {
            SettingsCmd::Show { json } => {
                let s = Settings::load_from(&dirs)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&s)?);
                } else {
                    print!("{}", s.to_toml_string()?);
                }
            }
            SettingsCmd::Path => println!("{}", dirs.settings_file().display()),
        },
    }
    Ok(ExitCode::SUCCESS)
}

/// At `let argv: Vec<String> = …`: Hidden modes: the runner a review's background terminal starts,
/// and the fake reviewer that tests and smoke runs point `reviewer_command` at.
///
/// At `let cli = match Cli::try_parse()`: Exit codes: 0 ok, 1 error (including bad usage), 2 not
/// found, or a refused `decide` or `result`.
fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match argv.first().map(String::as_str) {
        Some(kiln_core::review::exec::EXEC_FLAG) => {
            return ExitCode::from(u8::try_from(kiln_core::review::exec::exec_main()).unwrap_or(1));
        }
        Some("--smoke-reviewer") => {
            return ExitCode::from(
                u8::try_from(kiln_core::review::fake::run(&argv[1..])).unwrap_or(1),
            );
        }
        _ => {}
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            let ok = !e.use_stderr();
            let _ = e.print();
            return if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            };
        }
    };
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(tickets::exit_code(&e))
        }
    }
}
