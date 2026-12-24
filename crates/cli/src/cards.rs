//! Card commands: list, show, resolve (schema: docs/CLI.md).

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{Result, bail};
use clap::Subcommand;
use kiln_core::Dirs;
use kiln_core::cards::{Card, CardOption, CardStore, DECISION_META};
use kiln_core::drift::answer_card;
use kiln_core::pr_card::{self, PrFacts};
use kiln_core::review::deliver::{Delivery, DeliveryStatus, DeliveryStore};
use kiln_core::scripts::card::{self as script, Step};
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
    /// Accepted review findings and answers, and whether they reached the agent.
    Deliveries {
        /// Include delivered and cancelled ones (default: pending only).
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Give up on a pending delivery (the card stays resolved).
    CancelDelivery {
        /// The finding card's ID or unique prefix.
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Pick one of an open card's options; this carries the decision out.
    Resolve {
        id: String,
        /// The option key, as listed by `cards show`; a question also takes `other` and
        /// `decline`.
        option: String,
        /// A note on the answer, or with `other` the answer itself (questions only).
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Leave an open card for later; it stays open.
    PutAside {
        id: String,
        /// Take it back.
        #[arg(long)]
        undo: bool,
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
        "label": c.label().as_str(),
        "title": c.title,
        "body_md": c.body_md,
        "options": c.options.iter().map(CardOption::to_json).collect::<Vec<_>>(),
        "answer": c.answer,
        "urgent": c.urgent,
        "evidence": if c.evidence.is_empty() { Value::Null } else { c.evidence.to_json() },
        "session": c.session.as_ref().map(|s| s.as_str()),
        "ticket": c.ticket,
        "workspace": c.workspace,
        "meta": c.meta,
        "created": stamp(c.created)?,
        "put_aside": c.put_aside,
        "resolved": match &c.resolved {
            Some(r) => json!({"option": r.option_key, "at": stamp(r.at)?, "text": r.text}),
            None => Value::Null,
        },
    }))
}

/// Every line of every step, each marked so nothing in a command can pass for Kiln's own text.
fn script_lines(steps: &[Step]) -> String {
    let mut out = String::new();
    for (n, step) in steps.iter().enumerate() {
        out.push_str(&format!(
            "step {} of {} ({}):\n",
            n + 1,
            steps.len(),
            step.tool
        ));
        for line in step.text.split('\n') {
            out.push_str(&format!("  | {line}\n"));
        }
    }
    out
}

/// The facts of a pull request card.
fn pr_lines(pr: &PrFacts) -> String {
    let c = pr.checks;
    let mut out = format!(
        "pull:     {}#{} into {} at {}\n\
         changes:  {} files (+{} -{})\n\
         checks:   {} passed, {} failed, {} running\n",
        pr.repo,
        pr.number,
        pr.base,
        pr.head,
        pr.files,
        pr.added,
        pr.removed,
        c.passed,
        c.failed,
        c.pending,
    );
    for (name, text) in [
        ("before", &pr.before),
        ("after", &pr.after),
        ("note", &pr.note),
    ] {
        if let Some(text) = text {
            out.push_str(&format!("{:<10}{text}\n", format!("{name}:")));
        }
    }
    out
}

pub(crate) fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Saving a Script needs a person who has seen the whole text: print it to stderr and ask on an
/// interactive terminal. An agent's shell has none, so an agent cannot approve its own Script.
fn confirm_script(dirs: &Dirs, card: &Card) -> Result<()> {
    let steps = script::steps_of(dirs, card)?;
    eprint!("{}", script_lines(&steps));
    if !std::io::stdin().is_terminal() {
        bail!(
            "saving a Script needs your approval: run this in an interactive terminal, or \
             approve the card in the Kiln app; nothing was saved"
        );
    }
    eprint!("Save exactly this to scripts/? [y/N] ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    if !is_yes(&answer) {
        bail!("nothing was saved");
    }
    Ok(())
}

/// `{"steps": [{tool, text}]}` of an open Script card, or `{"error": ...}`; null otherwise.
fn script_json(dirs: &Dirs, c: &Card) -> Value {
    if !script::is_script(c) || !c.is_open() {
        return Value::Null;
    }
    match script::steps_of(dirs, c) {
        Ok(steps) => json!({"steps": steps.iter()
            .map(|s| json!({"tool": s.tool, "text": s.text}))
            .collect::<Vec<_>>()}),
        Err(e) => json!({"error": e.to_string()}),
    }
}

/// At `s.index.sync_sessions(dirs, …`: Bring Sessions (and so drift cards) up to date first.
///
/// At `let c = answer_card(&s.ws, dirs, &card.id, …`: The full ID: what was confirmed is what is
/// resolved.
pub fn run(mut s: Session, dirs: &Dirs, cmd: CardsCmd) -> Result<()> {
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
                let mut v = with_delivery(card_json(c)?, c, &ds)?;
                v["script"] = script_json(dirs, c);
                return print_json(&v);
            }
            println!("{}  {}", c.id, c.title);
            println!("kind:     {}", c.kind.as_str());
            println!("label:    {}", c.label().as_str());
            if let Some(s) = &c.session {
                println!("session:  {s}");
            }
            if let Some(t) = &c.ticket {
                println!("ticket:   {t}");
            }
            println!("created:  {}", stamp(c.created)?);
            if c.urgent {
                println!("urgent:   yes");
            }
            if let Some(answer) = &c.answer {
                println!("answer:   {answer}");
            }
            match &c.resolved {
                Some(r) => println!("resolved: {} ({})", r.option_key, stamp(r.at)?),
                None => println!("resolved: no"),
            }
            if let Some(d) = ds.iter().find(|d| d.id == c.id) {
                println!("delivery: {}", delivery_label(d));
            }
            if let Some(pr) = PrFacts::of(c) {
                print!("{}", pr_lines(&pr));
            }
            if !c.body_md.is_empty() {
                println!("\n{}", c.body_md);
            }
            if script::is_script(c) && c.is_open() {
                match script::steps_of(dirs, c) {
                    Ok(steps) => print!("\n{}", script_lines(&steps)),
                    Err(e) => println!("\n{e}"),
                }
            }
            for o in &c.options {
                let tag = if o.recommended { " (recommended)" } else { "" };
                println!("  {:<12} {}{tag}", o.key, o.label);
                for (name, text) in [("gives", &o.gives), ("gets", &o.gets), ("does", &o.effect)] {
                    if let Some(text) = text {
                        println!("      {name:<6} {text}");
                    }
                }
            }
            for f in &c.evidence.files {
                match f.line {
                    Some(line) => println!("file:     {}:{line}", f.path),
                    None => println!("file:     {}", f.path),
                }
            }
            if c.evidence.diff {
                println!("diff:     of this Session");
            }
            if let Some(image) = &c.evidence.image {
                println!("image:    {image}");
            }
            if let Some(mock) = &c.evidence.mock {
                println!("mock-up:  {}", mock.path);
            }
            Ok(())
        }
        CardsCmd::Resolve {
            id,
            option,
            text,
            json,
        } => {
            let log = store.load()?;
            let card = log.find(&id)?;
            if card.meta["type"] == DECISION_META
                && let Some(own) = &card.session
                && std::env::var("KILN_SESSION").is_ok_and(|v| v == own.as_str())
            {
                bail!(
                    "card {} is your own question: only the user answers it",
                    card.id
                );
            }
            if script::is_script(card) && card.is_open() && option == script::SAVE {
                confirm_script(dirs, card)?;
            }
            if kiln_core::proposals::is_proposal(card) && card.is_open() {
                crate::propose::confirm(dirs, card, &option, text.as_deref())?;
            }
            let by_agent = std::env::var_os("KILN_SESSION").is_some_and(|v| !v.is_empty());
            let c = answer_card(&s.ws, dirs, &card.id, &option, text.as_deref(), by_agent)?;
            let ds = deliveries.load()?;
            let pr = PrFacts::of(&c);
            if let Some(pr) = &pr
                && c.is_open()
                && option != pr_card::CHAT
            {
                let why = pr.note.as_deref().unwrap_or("not merged or closed");
                bail!("card {} stays open: {why}", c.id);
            }
            if json {
                return print_json(&with_delivery(card_json(&c)?, &c, &ds)?);
            }
            if pr.is_some() {
                if let Some(r) = &c.resolved {
                    println!("{} {}", r.text.as_deref().unwrap_or(&r.option_key), c.id);
                } else {
                    println!("card {} stays open", c.id);
                }
                return Ok(());
            }
            println!("resolved {}: {option}", c.id);
            for file in kiln_core::proposals::saved_files(&c) {
                println!("changed: {} (not committed)", file.display());
            }
            if let Some(d) = ds.iter().find(|d| d.id == c.id) {
                println!("delivery: {}", delivery_label(d));
            }
            Ok(())
        }
        CardsCmd::PutAside { id, undo, json } => {
            let c = store.put_aside(&id, !undo)?;
            if json {
                let ds = deliveries.load()?;
                return print_json(&with_delivery(card_json(&c)?, &c, &ds)?);
            }
            let what = if undo { "took back" } else { "put aside" };
            println!("{what} {}", c.id);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_text_is_printed_whole_and_only_yes_saves() {
        let long = "a".repeat(5000);
        let steps = [Step {
            tool: "Bash".into(),
            text: format!("{long}\nstep 2 of 2 (Bash):"),
        }];
        assert_eq!(
            script_lines(&steps),
            format!("step 1 of 1 (Bash):\n  | {long}\n  | step 2 of 2 (Bash):\n")
        );
        assert!(is_yes("y\n") && is_yes(" YES "));
        assert!(!is_yes("") && !is_yes("n") && !is_yes("yep"));
    }
}
