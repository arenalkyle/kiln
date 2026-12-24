//! `kiln scripts`: command paths worth saving as Scripts (schema: docs/CLI.md).

use anyhow::Result;
use clap::{Args, Subcommand};
use kiln_core::Dirs;
use kiln_core::scripts::{Candidate, SessionSteps, Thresholds, detect};
use serde_json::{Value, json};

use crate::tickets::{Session, print_json, stamp};

#[derive(Subcommand)]
pub enum ScriptsCmd {
    /// Long or repeated command paths and multi-hop lookups in recent Sessions.
    Candidates(CandidatesArgs),
}

#[derive(Args)]
pub struct CandidatesArgs {
    /// Only what this Session (ID or unique prefix) took part in; it and the Sessions before it
    /// are looked at.
    #[arg(long)]
    session: Option<String>,
    /// How many Sessions to look at, newest first.
    #[arg(long, default_value_t = 20)]
    last: usize,
    #[arg(long)]
    json: bool,
}

fn candidate_json(c: &Candidate) -> Result<Value> {
    let occurrences = c
        .occurrences
        .iter()
        .map(|o| {
            Ok(json!({
                "ts": stamp(o.ts)?,
                "session": o.refs.first().map(|r| r.session.as_str()),
                "records": o.refs.iter().map(|r| r.record).collect::<Vec<_>>(),
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    let steps: Vec<Value> = c
        .steps
        .iter()
        .map(|s| json!({"tool": s.tool, "preview": s.preview}))
        .collect();
    Ok(json!({
        "key": c.key,
        "kind": c.kind.as_str(),
        "steps": steps,
        "occurrences": occurrences,
        "maybe_secret": c.maybe_secret,
    }))
}

/// At `for record in s`: Newest first; IDs sort by start time.
pub fn run(s: &mut Session, dirs: &Dirs, command: ScriptsCmd) -> Result<()> {
    let ScriptsCmd::Candidates(args) = command;
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let target = match &args.session {
        Some(text) => Some(s.index.session(text)?.id),
        None => None,
    };
    let mut steps = Vec::new();
    for record in s
        .index
        .sessions()?
        .iter()
        .filter(|r| target.as_ref().is_none_or(|t| r.id <= *t))
        .take(args.last.max(1))
    {
        let log = dirs.events_dir().join(format!("{}.jsonl", record.id));
        steps.push(SessionSteps::load(&record.id, &log)?);
    }
    let mut found = detect(&steps, &Thresholds::default());
    if let Some(t) = &target {
        found.retain(|c| c.sessions().contains(t.as_str()));
    }
    if args.json {
        let items = found
            .iter()
            .map(candidate_json)
            .collect::<Result<Vec<_>>>()?;
        return print_json(&json!({"candidates": items}));
    }
    for c in &found {
        println!(
            "{}  {:<8} x{} in {} session(s)",
            c.key,
            c.kind.as_str(),
            c.occurrences.len(),
            c.sessions().len()
        );
        for step in &c.steps {
            println!(
                "    {}: {}",
                step.tool,
                step.preview
                    .as_deref()
                    .unwrap_or("(hidden: may hold a secret)")
            );
        }
    }
    Ok(())
}
