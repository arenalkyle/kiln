//! `kiln todo`: the user's todo list, `todo.md` in the Workspace (docs/CLI.md, "Todo").

use anyhow::Result;
use clap::{Args, Subcommand};
use kiln_core::Workspace;
use kiln_core::todo::{self, Band, Item, Op, TodoDoc};
use serde_json::{Value, json};

use crate::tickets::print_json;

#[derive(Args)]
pub struct TodoArgs {
    #[command(subcommand)]
    command: Option<TodoCmd>,
    /// With no subcommand: list as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum TodoCmd {
    /// Add an item at the end of a priority (Medium unless --high or --low).
    Add {
        text: String,
        #[arg(long, conflicts_with = "low")]
        high: bool,
        #[arg(long)]
        low: bool,
        #[arg(long)]
        json: bool,
    },
    /// Tick off the open item with this number.
    Done {
        n: usize,
        #[arg(long)]
        json: bool,
    },
    /// Reorder an open item: to another number, or to the end of a priority.
    #[command(group(clap::ArgGroup::new("where").required(true).args(["to", "high", "medium", "normal", "low"])))]
    Move {
        n: usize,
        /// The number it gets; it takes the priority of the item that has that number now.
        #[arg(long)]
        to: Option<usize>,
        #[arg(long)]
        high: bool,
        #[arg(long)]
        medium: bool,
        /// Legacy name of `--medium`, kept for scripts.
        #[arg(long, hide = true)]
        normal: bool,
        #[arg(long)]
        low: bool,
        #[arg(long)]
        json: bool,
    },
}

fn entry(n: Option<usize>, item: &Item) -> Value {
    json!({"n": n, "text": item.text(), "priority": item.band, "done": item.done()})
}

fn listing(doc: &TodoDoc) -> Value {
    let open: Vec<Value> = doc
        .open()
        .iter()
        .enumerate()
        .map(|(i, item)| entry(Some(i + 1), item))
        .collect();
    let done: Vec<Value> = doc.done().iter().map(|item| entry(None, item)).collect();
    json!({"open": open, "done": done})
}

fn print(doc: &TodoDoc, as_json: bool) -> Result<()> {
    if as_json {
        return print_json(&listing(doc));
    }
    let open = doc.open();
    if open.is_empty() {
        println!("nothing to do");
    }
    for (i, item) in open.iter().enumerate() {
        println!("{:>3}  {:<6}  {}", i + 1, item.band.title(), item.text());
    }
    Ok(())
}

pub fn run(ws: &Workspace, args: TodoArgs) -> Result<()> {
    let Some(command) = args.command else {
        return print(&todo::load(ws)?, args.json);
    };
    let (doc, as_json) = match command {
        TodoCmd::Add {
            text,
            high,
            low,
            json,
        } => {
            let band = match (high, low) {
                (true, _) => Band::High,
                (_, true) => Band::Low,
                _ => Band::Medium,
            };
            (todo::change(ws, &Op::Add { text, band })?.0, json)
        }
        TodoCmd::Done { n, json } => {
            let (doc, _) = todo::change_with(ws, |doc| {
                let item = todo::numbered(&doc.open(), n)?.key.clone();
                Ok(Op::SetDone { item, done: true })
            })?;
            (doc, json)
        }
        TodoCmd::Move {
            n,
            to,
            high,
            medium: _,
            normal: _,
            low,
            json,
        } => {
            let (doc, _) = todo::change_with(ws, |doc| {
                if let Some(to) = to {
                    return doc.move_to_number(n, to);
                }
                let item = todo::numbered(&doc.open(), n)?.key.clone();
                let band = if high {
                    Band::High
                } else if low {
                    Band::Low
                } else {
                    Band::Medium
                };
                Ok(Op::Move {
                    item,
                    band,
                    before: None,
                })
            })?;
            (doc, json)
        }
    };
    print(&doc, as_json || args.json)
}
