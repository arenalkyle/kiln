//! `kiln search` (schema: docs/CLI.md).

use anyhow::Result;
use clap::{Args, ValueEnum};
use kiln_core::Dirs;
use kiln_core::search::{Excerpt, PieceKind, SearchIndex, SearchQuery, TicketNames};
use kiln_core::session::short_id;
use serde_json::json;

use crate::tickets::{Session, print_json, stamp};

#[derive(Clone, Copy, ValueEnum)]
pub enum Kind {
    Prompt,
    Reply,
    Command,
    File,
}

impl From<Kind> for PieceKind {
    fn from(k: Kind) -> Self {
        match k {
            Kind::Prompt => Self::Prompt,
            Kind::Reply => Self::Reply,
            Kind::Command => Self::Command,
            Kind::File => Self::File,
        }
    }
}

#[derive(Args)]
pub struct SearchArgs {
    /// Words that must all occur, the last one as a beginning. Quote a phrase.
    #[arg(required_unless_present = "rebuild")]
    words: Vec<String>,
    /// Only Sessions of this Ticket or External ticket.
    #[arg(long)]
    ticket: Option<String>,
    #[arg(long, value_enum)]
    kind: Option<Kind>,
    /// The most Sessions shown.
    #[arg(long, default_value_t = 20)]
    limit: usize,
    /// Empty the search index and read everything again.
    #[arg(long)]
    rebuild: bool,
    #[arg(long)]
    json: bool,
}

/// An argument with spaces was quoted on the command line, so it stays a phrase.
fn query_text(words: &[String]) -> String {
    words
        .iter()
        .map(|w| {
            if w.contains(char::is_whitespace) && !w.contains('"') {
                format!("\"{w}\"")
            } else {
                w.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The excerpt with each match in brackets.
fn marked(e: &Excerpt) -> String {
    let mut out = e.text.clone();
    for &(from, to) in e.marks.iter().rev() {
        out.insert(to, ']');
        out.insert(from, '[');
    }
    out
}

pub fn run(mut s: Session, dirs: &Dirs, args: SearchArgs) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let mut index = SearchIndex::open(&s.ws, dirs)?;
    if args.rebuild {
        index.clear()?;
    }
    index.sync(dirs, &TicketNames::from_index(&s.index)?, &|| false)?;
    let found = index.search(&SearchQuery {
        text: query_text(&args.words),
        ticket: args.ticket,
        kind: args.kind.map(Into::into),
        limit: args.limit,
    })?;
    if args.json {
        let mut sessions = Vec::new();
        for h in &found.hits {
            let mut excerpts = Vec::new();
            for e in &h.excerpts {
                excerpts.push(json!({
                    "kind": e.kind.as_str(),
                    "at": stamp(e.at)?,
                    "text": e.text,
                    "marks": e.marks,
                }));
            }
            sessions.push(json!({
                "session": h.session,
                "ticket": h.ticket,
                "title": h.title,
                "cwd": h.cwd,
                "started_at": stamp(h.started_at)?,
                "excerpts": excerpts,
            }));
        }
        return print_json(&json!({ "complete": found.complete, "sessions": sessions }));
    }
    for h in &found.hits {
        let ticket = h.ticket.as_deref().unwrap_or("Scratch");
        println!(
            "{}  {ticket}  {}  {}",
            short_id(&h.session),
            stamp(h.started_at)?,
            h.cwd
        );
        for e in &h.excerpts {
            println!("    {:<8} {}", e.kind.as_str(), marked(e));
        }
    }
    if found.hits.is_empty() && !args.words.is_empty() {
        println!("Nothing found.");
    }
    Ok(())
}
