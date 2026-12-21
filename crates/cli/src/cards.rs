//! Card commands: list, show, resolve (schema: docs/CLI.md).

use anyhow::Result;
use clap::Subcommand;
use kiln_core::Dirs;
use kiln_core::cards::{Card, CardStore};
use kiln_core::drift::resolve_card;
use kiln_core::review::deliver::{Delivery, DeliveryStatus, DeliveryStore};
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
    /// Accepted review findings and whether they reached the agent.
    Deliveries {
        /// Include delivered and cancelled ones (default: pending only).
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Give up on a pending delivery of an accepted finding (the card stays resolved).
    CancelDelivery {
        /// The finding card's ID or unique prefix.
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

/// `{status, queued, at, terminal, session, text}` of a delivery.
pub fn delivery_json(d: &Delivery) -> Result<Value> {
    let (status, at, terminal) = match &d.status {
        DeliveryStatus::Pending => ("pending", None, None),
        DeliveryStatus::Delivered { at, terminal } => ("delivered", Some(*at), *terminal),
        DeliveryStatus::Cancelled { at } => ("cancelled", Some(*at), None),
    };
    Ok(json!({
        "card": d.id,
        "status": status,
        "queued": stamp(d.queued)?,
        "at": at.map(stamp).transpose()?,
        "terminal": terminal,
        "session": d.session,
        "ticket": d.ticket,
        "title": d.title,
        "text": d.text,
    }))
}

fn with_delivery(mut v: Value, c: &Card, deliveries: &[Delivery]) -> Result<Value> {
    let d = deliveries.iter().find(|d| d.id == c.id);
    v["delivery"] = d.map(delivery_json).transpose()?.unwrap_or(Value::Null);
    Ok(v)
}

fn delivery_label(d: &Delivery) -> String {
    match &d.status {
        DeliveryStatus::Pending => {
            "pending (sent by the running Kiln app when the agent is idle)".into()
        }
        DeliveryStatus::Delivered { .. } => "delivered".into(),
        DeliveryStatus::Cancelled { .. } => "cancelled".into(),
    }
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
    let deliveries = DeliveryStore::for_dirs(dirs);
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
                let ds = deliveries.load()?;
                let items = cards
                    .iter()
                    .map(|c| with_delivery(card_json(c)?, c, &ds))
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
            let ds = deliveries.load()?;
            if json {
                return print_json(&with_delivery(card_json(c)?, c, &ds)?);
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
            if let Some(d) = ds.iter().find(|d| d.id == c.id) {
                println!("delivery: {}", delivery_label(d));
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
            let ds = deliveries.load()?;
            if json {
                return print_json(&with_delivery(card_json(&c)?, &c, &ds)?);
            }
            println!("resolved {}: {option}", c.id);
            if let Some(d) = ds.iter().find(|d| d.id == c.id) {
                println!("delivery: {}", delivery_label(d));
            }
            Ok(())
        }
        CardsCmd::Deliveries { all, json } => {
            let key = workspace_key_of(&s.ws);
            let ds: Vec<Delivery> = deliveries
                .load()?
                .into_iter()
                .filter(|d| d.workspace == key && (all || d.is_pending()))
                .collect();
            if json {
                let items = ds.iter().map(delivery_json).collect::<Result<Vec<_>>>()?;
                return print_json(&json!({ "deliveries": items }));
            }
            for d in &ds {
                println!(
                    "{:<20} {:<10} {}",
                    d.id,
                    delivery_label(d).split(' ').next().unwrap_or(""),
                    d.title
                );
            }
            Ok(())
        }
        CardsCmd::CancelDelivery { id, json } => {
            let d = deliveries.cancel(&id)?;
            if json {
                return print_json(&delivery_json(&d)?);
            }
            println!("cancelled the delivery of {}", d.id);
            Ok(())
        }
    }
}
