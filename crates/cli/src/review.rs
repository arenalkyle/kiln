//! `kiln review`: a manual review of a Session's or a Ticket's diff (schema: docs/CLI.md).

use anyhow::{Result, bail};
use clap::Args;
use kiln_core::Dirs;
use kiln_core::review::{
    Env, Launcher, Outcome, Request, review, session_request, ticket_requests,
};
use kiln_core::terminal::TerminalService;
use serde_json::{Value, json};

use crate::tickets::{Session, print_json};

#[derive(Args)]
pub struct ReviewArgs {
    /// Session ID or unique prefix.
    #[arg(required_unless_present = "ticket")]
    session: Option<String>,
    /// Review the whole-Ticket diff instead of one Session's.
    #[arg(long, conflicts_with = "session")]
    ticket: Option<String>,
    /// With --ticket: the repository (root folder) to review when the Ticket changed several.
    #[arg(long, requires = "ticket")]
    repo: Option<String>,
    #[arg(long)]
    json: bool,
}

fn request(s: &Session, args: &ReviewArgs) -> Result<Request> {
    if let Some(ticket) = &args.ticket {
        let mut all = ticket_requests(&s.index, &s.ws, ticket)?;
        if let Some(repo) = &args.repo {
            let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_lowercase();
            all.retain(|r| norm(&r.diff.repo) == norm(repo));
            if all.is_empty() {
                bail!("{ticket} changed no repository {repo}");
            }
        }
        if all.len() > 1 {
            let repos: Vec<&str> = all.iter().map(|r| r.diff.repo.as_str()).collect();
            bail!(
                "{ticket} changed {} repositories; pick one with --repo: {}",
                all.len(),
                repos.join(", ")
            );
        }
        return Ok(all.remove(0));
    }
    let session = args.session.as_deref().unwrap_or_default();
    Ok(session_request(&s.index, &s.ws, session)?)
}

fn outcome_json(o: &Outcome) -> Value {
    json!({
        "review": o.id,
        "status": o.status.as_str(),
        "exit": o.exit,
        "findings": o.findings,
        "cards": o.cards.iter().map(|c| json!({"id": c.id, "kind": c.kind.as_str(), "title": c.title})).collect::<Vec<_>>(),
        "error": o.error,
        "dir": o.dir,
    })
}

pub fn run(s: &mut Session, dirs: &Dirs, args: ReviewArgs) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let req = request(s, &args)?;
    let env = Env {
        dirs: dirs.clone(),
        settings: s.settings.clone(),
        service: TerminalService::new(),
        launcher: Launcher::current_exe()?,
    };
    if !args.json {
        eprintln!(
            "reviewing {} file(s) with {} (up to {} s)...",
            req.diff.files.len(),
            s.settings.reviewer_cli.as_str(),
            s.settings.review_timeout_secs
        );
    }
    let out = review(&env, &req)?;
    env.service.close_all();
    if args.json {
        return print_json(&outcome_json(&out));
    }
    println!("review {}: {}", out.id, out.status.as_str());
    if let Some(e) = &out.error {
        println!("  {e}");
    }
    for c in &out.cards {
        println!("  {}  {}", c.id, c.title);
    }
    if out.cards.is_empty() && out.findings > 0 {
        println!("  {} finding(s), all already open as cards", out.findings);
    }
    println!("  files: {}", out.dir.display());
    Ok(())
}
