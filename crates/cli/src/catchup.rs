//! `kiln catchup`: the facts of everything since you last looked (schema: docs/CLI.md).

use anyhow::{Context, Result};
use clap::Args;
use kiln_core::Dirs;
use kiln_core::catchup::{Brief, Category, Fact, gather, last_viewed, mark_viewed};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::tickets::{Session, print_json, stamp};

#[derive(Args)]
pub struct CatchupArgs {
    /// Facts since this RFC 3339 time instead of since the last view.
    #[arg(long, conflicts_with = "mark_viewed")]
    since: Option<String>,
    /// Afterwards, remember that everything shown was seen.
    #[arg(long)]
    mark_viewed: bool,
    #[arg(long)]
    json: bool,
}

fn fact_json(f: &Fact) -> Result<Value> {
    Ok(json!({
        "category": f.kind.category().as_str(),
        "kind": f.kind.as_str(),
        "at": stamp(f.at)?,
        "new": f.new,
        "title": f.title,
        "detail": f.detail,
        "ticket": f.ticket,
        "session": f.session,
        "card": f.card,
        "files": f.files,
        "files_total": f.files_total,
        "added": f.added,
        "removed": f.removed,
    }))
}

fn brief_json(b: &Brief) -> Result<Value> {
    let themes = b
        .themes
        .iter()
        .map(|t| {
            Ok(json!({
                "kind": t.kind.as_str(),
                "name": t.name,
                "tickets": t.tickets,
                "facts": t.facts.iter().map(fact_json).collect::<Result<Vec<_>>>()?,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({
        "since": stamp(b.since)?,
        "first_view": b.first_view,
        "counts": {
            "decision": b.count(Category::Decision),
            "failure": b.count(Category::Failure),
            "done": b.count(Category::Done),
            "info": b.count(Category::Info),
        },
        "themes": themes,
    }))
}

/// `now` must be from before the Workspace was opened, so that nothing arriving while the facts
/// are read is marked as seen.
pub fn run(s: &mut Session, dirs: &Dirs, args: CatchupArgs, now: OffsetDateTime) -> Result<()> {
    let since = match &args.since {
        Some(text) => Some(
            OffsetDateTime::parse(text, &Rfc3339)
                .with_context(|| format!("bad --since {text:?}: use RFC 3339"))?,
        ),
        None => last_viewed(dirs, &s.ws),
    };
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let brief = gather(&s.index, dirs, since, now)?;
    if args.json {
        print_json(&brief_json(&brief)?)?;
    } else {
        println!("since {}", stamp(brief.since)?);
        if brief.themes.is_empty() {
            println!("nothing new");
        }
        for t in &brief.themes {
            println!("\n{}", t.name);
            for f in &t.facts {
                println!("  {:<8} {}", f.kind.category().as_str(), f.title);
            }
        }
    }
    if args.mark_viewed {
        mark_viewed(dirs, &s.ws, now)?;
    }
    Ok(())
}
