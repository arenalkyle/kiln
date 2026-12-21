//! Card commands: list, show, resolve (schema: docs/CLI.md).

use anyhow::Result;
use clap::Subcommand;
use kiln_core::Dirs;
use kiln_core::cards::{Card, CardStore};
use kiln_core::drift::resolve_card;
use kiln_core::session::workspace_key_of;
use serde_json::{Value, json};

use crate::tickets::{Session, print_json, stamp};

#[derive(Subcommand)]
pub enum CardsCmd {
    /// List this Workspace's cards, oldest first (open ones unless --all).
    List {
        /// Only open cards (the default).
        #[arg(long, conflicts_with = "all")]
        open: bool,
        /// Open and resolved cards.
        #[arg(long)]
        all: bool,
        /// Only cards of this kind.
        #[arg(long, value_parser = ["decision", "info"])]
        kind: Option<String>,
        /// Only cards about this Ticket or External ticket ID (case-insensitive).
        #[arg(long)]
        ticket: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// One card (ID or unique ID prefix).
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Pick one of an open card's options; this carries the decision out.
    Resolve {
        id: String,
        /// The option key, as listed by `cards show`.
        option: String,
        #[arg(long)]
        json: bool,
    },
}

pub fn card_json(c: &Card) -> Result<Value> {
    Ok(json!({
        "id": c.id,
        "kind": c.kind.as_str(),
        "title": c.title,
        "body_md": c.body_md,
        "options": c.options.iter().map(|o| json!({"key": o.key, "label": o.label})).collect::<Vec<_>>(),
        "session": c.session.as_ref().map(|s| s.as_str()),
        "ticket": c.ticket,
        "workspace": c.workspace,
        "meta": c.meta,
        "created": stamp(c.created)?,
        "resolved": match &c.resolved {
            Some(r) => json!({"option": r.option_key, "at": stamp(r.at)?}),
            None => Value::Null,
        },
    }))
}

pub fn run(mut s: Session, dirs: &Dirs, cmd: CardsCmd) -> Result<()> {
    // Bring Sessions (and so drift cards) up to date first.
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let key = workspace_key_of(&s.ws);
    let store = CardStore::new(dirs.cards_file());
    match cmd {
        CardsCmd::List {
            all,
            kind,
            ticket,
            json,
            ..
        } => {
            let log = store.load()?;
            let cards: Vec<&Card> = log
                .cards
                .iter()
                .filter(|c| c.workspace == key && (all || c.is_open()))
                .filter(|c| kind.as_deref().is_none_or(|k| c.kind.as_str() == k))
                .filter(|c| {
                    ticket.as_deref().is_none_or(|t| {
                        c.ticket
                            .as_deref()
                            .is_some_and(|x| x.eq_ignore_ascii_case(t.trim()))
                    })
                })
                .collect();
            if json {
                let items = cards
                    .iter()
                    .map(|c| card_json(c))
                    .collect::<Result<Vec<_>>>()?;
                return print_json(&json!({ "cards": items }));
            }
            for c in cards {
                let state = c.resolved.as_ref().map_or_else(
                    || "open".to_owned(),
                    |r| format!("resolved ({})", r.option_key),
                );
                println!(
                    "{:<20} {:<8} {:<18} {}",
                    c.id,
                    c.kind.as_str(),
                    state,
                    c.title
                );
            }
            Ok(())
        }
        CardsCmd::Show { id, json } => {
            let log = store.load()?;
            let c = log.find(&id)?;
            if json {
                return print_json(&card_json(c)?);
            }
            println!("{}  {}", c.id, c.title);
            println!("kind:     {}", c.kind.as_str());
            if let Some(s) = &c.session {
                println!("session:  {s}");
            }
            if let Some(t) = &c.ticket {
                println!("ticket:   {t}");
            }
            println!("created:  {}", stamp(c.created)?);
            match &c.resolved {
                Some(r) => println!("resolved: {} ({})", r.option_key, stamp(r.at)?),
                None => println!("resolved: no"),
            }
            if !c.body_md.is_empty() {
                println!("\n{}", c.body_md);
            }
            for o in &c.options {
                println!("  {:<12} {}", o.key, o.label);
            }
            Ok(())
        }
        CardsCmd::Resolve { id, option, json } => {
            let c = resolve_card(&s.ws, dirs, &id, &option)?;
            if json {
                return print_json(&card_json(&c)?);
            }
            println!("resolved {}: {option}", c.id);
            Ok(())
        }
    }
}
