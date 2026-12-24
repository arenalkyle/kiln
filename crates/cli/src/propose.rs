//! `kiln propose`: an agent proposes a Skill, a hook or a Script on a card (docs/CLI.md,
//! "Propose").

use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::{Args, ValueEnum};
use kiln_core::Dirs;
use kiln_core::cards::{Card, CardStore};
use kiln_core::proposals::{self, Destination, Kind, Outcome, Plan};
use serde_json::json;

use crate::cards::card_json;
use crate::tickets::{Session, print_json};

#[derive(Clone, Copy, ValueEnum)]
pub enum What {
    Skill,
    Hook,
    Script,
}

#[derive(Args)]
pub struct ProposeArgs {
    #[arg(value_enum)]
    what: What,
    /// The draft: a `SKILL.md`, a hook as JSON, or the Script's commands; at most 8 KiB.
    #[arg(long, value_name = "DRAFT")]
    file: String,
    /// One sentence of at most 25 words: what saving it would spare the user.
    #[arg(long)]
    why: String,
    /// Check the proposal and write nothing.
    #[arg(long)]
    check: bool,
    #[arg(long)]
    json: bool,
}

pub fn run(s: &mut Session, dirs: &Dirs, a: ProposeArgs) -> Result<ExitCode> {
    let Some(id) = std::env::var("KILN_SESSION").ok().filter(|v| !v.is_empty()) else {
        bail!("KILN_SESSION is not set: `kiln propose` only works inside a Session of Kiln");
    };
    let session = match s.index.session(&id) {
        Ok(session) => session,
        Err(_) => {
            s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
            s.index.session(&id)?
        }
    };
    let kind = match a.what {
        What::Skill => Kind::Skill,
        What::Hook => Kind::Hook,
        What::Script => Kind::Script,
    };
    let store = CardStore::new(dirs.cards_file());
    let base = std::env::current_dir()?;
    let outcome = proposals::propose(&store, &session, &base, kind, &a.file, &a.why, !a.check)?;
    let (card, existing) = match outcome {
        Outcome::Refused(rules) => {
            eprintln!("error: nothing was proposed:");
            for rule in rules {
                eprintln!("- {rule}");
            }
            return Ok(ExitCode::from(2));
        }
        Outcome::Valid => {
            if a.json {
                print_json(&json!({"ok": true}))?;
            } else {
                println!("ok");
            }
            return Ok(ExitCode::SUCCESS);
        }
        Outcome::Added(card) => (card, true),
        Outcome::Raised(card) => (card, false),
    };
    if a.json {
        let mut v = card_json(&card)?;
        v["existing"] = json!(existing);
        print_json(&v)?;
    } else {
        println!("{}", card.id);
    }
    Ok(ExitCode::SUCCESS)
}

/// Everything that saving would write, each line of a file behind `  | `.
fn plan_lines(plan: &Plan) -> String {
    let mut out = String::new();
    for (path, text) in &plan.files {
        out.push_str(&format!("new file {}:\n", path.display()));
        for line in text.lines() {
            out.push_str(&format!("  | {line}\n"));
        }
    }
    if let Some(settings) = &plan.settings {
        out.push_str(&format!("one entry in {}", settings.path.display()));
        if let Some(command) = &plan.command {
            out.push_str(&format!(", running by itself:\n  | {command}"));
        }
        out.push('\n');
    }
    for path in &plan.taken {
        out.push_str(&format!("already there: {}\n", path.display()));
    }
    out
}

/// Shows all of a Skill or hook card and asks on the terminal; an error means do not save.
pub fn confirm(dirs: &Dirs, card: &Card, option: &str, name: Option<&str>) -> Result<()> {
    let Some(to) = Destination::from_option(option) else {
        return Ok(());
    };
    let Some(user_dir) = proposals::user_config(dirs, |k| std::env::var_os(k)) else {
        bail!("the home folder is unknown; nothing was saved");
    };
    let plan = proposals::plan(card, to, name.map(str::trim), &user_dir)?;
    eprintln!("{}\n{}", card.title, card.body_md);
    eprint!("{}", plan_lines(&plan));
    if card.meta["what"] == "hook" {
        eprintln!("the draft:");
        for line in proposals::draft_of(card)?.lines() {
            eprintln!("  | {line}");
        }
    }
    if !plan.taken.is_empty() {
        bail!("the name is taken: pick a new one with --text; nothing was saved");
    }
    if !std::io::stdin().is_terminal() {
        bail!(
            "saving a proposal needs your approval: run this in an interactive terminal, or \
             approve the card in the Kiln app; nothing was saved"
        );
    }
    eprint!("Save exactly this? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    if !crate::cards::is_yes(&answer) {
        bail!("nothing was saved");
    }
    Ok(())
}
