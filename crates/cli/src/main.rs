//! `kiln`: CLI for agents and scripts. Every read command takes `--json`.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use kiln_core::{Dirs, Settings, Workspace};
use serde_json::json;

#[derive(Parser)]
#[command(name = "kiln", version, about = "Kiln command line")]
struct Cli {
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

fn run(cli: Cli) -> Result<()> {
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
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(1)
        }
    }
}
