//! Git commands: `diff`, `git prune`, `worktree` (schema: docs/CLI.md).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use kiln_core::Dirs;
use kiln_core::git::diff::FileChange;
use kiln_core::git::report::{RepoDiff, SessionDiff, session_diff, ticket_diff};
use kiln_core::git::worktree;
use serde_json::{Value, json};

use crate::tickets::{Session, print_json};

#[derive(Args)]
pub struct DiffArgs {
    /// Session ID or unique prefix.
    #[arg(required_unless_present = "ticket")]
    session: Option<String>,
    /// The whole-Ticket diff (earliest start to latest end) instead of one Session's.
    #[arg(long, conflicts_with = "session")]
    ticket: Option<String>,
    /// The changed files with line counts (the default).
    #[arg(long, conflicts_with = "patch")]
    stat: bool,
    /// The unified patch of one file.
    #[arg(long, value_name = "FILE", conflicts_with = "ticket")]
    patch: Option<String>,
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
pub enum GitCmd {
    /// Delete snapshot refs of Sessions that ended long ago.
    Prune {
        /// Age in days. Default: twice Settings `done_retention_days`, at least 7.
        #[arg(long, value_name = "DAYS")]
        older_than: Option<u32>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum WorktreeCmd {
    /// List the Ticket worktrees (`kiln/<ticket>` branches) of the current repository.
    List {
        /// Repository folder. Default: the current directory.
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Remove a Ticket's worktree; the branch stays.
    Remove {
        ticket: String,
        /// Remove even with uncommitted changes.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

fn change_json(f: &FileChange) -> Value {
    json!({
        "path": f.path,
        "old_path": f.old_path,
        "status": f.status.to_string(),
        "added": f.added,
        "removed": f.removed,
        "binary": f.is_binary(),
    })
}

fn repo_json(d: &RepoDiff) -> Value {
    json!({
        "repo": d.repo,
        "from": d.from,
        "to": d.to,
        "live": d.live,
        "sessions": d.sessions,
        "files": d.files.iter().map(change_json).collect::<Vec<_>>(),
        "added": d.added(),
        "removed": d.removed(),
    })
}

fn print_stat(d: &RepoDiff) {
    let live = if d.live { " (so far)" } else { "" };
    println!("{}{live}", d.repo);
    for f in &d.files {
        let name = match &f.old_path {
            Some(old) => format!("{old} -> {}", f.path),
            None => f.path.clone(),
        };
        match (f.added, f.removed) {
            (Some(a), Some(r)) => println!("{}  {name}  +{a} -{r}", f.status),
            _ => println!("{}  {name}  (binary)", f.status),
        }
    }
    println!(
        "{} file(s) changed, +{} -{}",
        d.files.len(),
        d.added(),
        d.removed()
    );
}

pub fn diff(s: &mut Session, dirs: &Dirs, args: DiffArgs) -> Result<()> {
    // Reads new events first, which also takes the end snapshots of Sessions that just ended.
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    if let Some(ticket) = args.ticket {
        let diffs = ticket_diff(&s.index, &ticket)?;
        if args.json {
            let repos: Vec<Value> = diffs.iter().map(repo_json).collect();
            return print_json(&json!({ "ticket": ticket, "repos": repos }));
        }
        if diffs.is_empty() {
            println!("no snapshots for {ticket}");
        }
        for d in &diffs {
            print_stat(d);
        }
        return Ok(());
    }
    let id = args.session.unwrap_or_default();
    let record = s.index.session(&id)?;
    let result = session_diff(&s.index, &record)?;
    let (status, reason, found) = match &result {
        SessionDiff::NotARepo => ("not_a_repo", Some("not a git repo".to_owned()), None),
        SessionDiff::NoSnapshot(why) => ("no_snapshot", Some(why.clone()), None),
        SessionDiff::Diff(d) => ("ok", None, Some(d)),
    };
    if let Some(file) = &args.patch {
        let Some(d) = found else {
            bail!("{}", reason.unwrap_or_default());
        };
        let Some(patch) = d.patch(file)? else {
            bail!("the Session did not change {file}");
        };
        if args.json {
            return print_json(&json!({"session": record.id, "file": file, "patch": patch}));
        }
        print!("{patch}");
        return Ok(());
    }
    if args.json {
        return print_json(&json!({
            "session": record.id,
            "status": status,
            "reason": reason,
            "diff": found.map(repo_json),
        }));
    }
    match (found, reason) {
        (Some(d), _) => print_stat(d),
        (None, Some(r)) => println!("{r}"),
        (None, None) => {}
    }
    Ok(())
}

pub fn git(s: &mut Session, dirs: &Dirs, cmd: GitCmd) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    match cmd {
        GitCmd::Prune { older_than, json } => {
            let days = older_than.unwrap_or_else(|| s.settings.snapshot_prune_days());
            let report = s
                .index
                .prune_snapshots(Duration::from_secs(u64::from(days) * 86_400))?;
            if json {
                return print_json(&json!({
                    "older_than_days": days,
                    "sessions": report.sessions,
                    "refs": report.refs,
                }));
            }
            println!(
                "pruned {} snapshot ref(s) of {} Session(s) older than {days} days",
                report.refs, report.sessions
            );
            Ok(())
        }
    }
}

fn repo_dir(repo: Option<PathBuf>) -> Result<PathBuf> {
    Ok(match repo {
        Some(p) => p,
        None => std::env::current_dir()?,
    })
}

pub fn worktree_cmd(cmd: WorktreeCmd) -> Result<()> {
    match cmd {
        WorktreeCmd::List { repo, json } => {
            let dir = repo_dir(repo)?;
            let all = worktree::list(&dir)?;
            let mut items = Vec::new();
            for w in all.iter().filter(|w| !w.main && w.ticket().is_some()) {
                let dirty = worktree::is_dirty(&w.path).unwrap_or(false);
                items.push((w, dirty));
            }
            if json {
                let list: Vec<Value> = items
                    .iter()
                    .map(|(w, dirty)| {
                        json!({
                            "ticket": w.ticket(),
                            "path": w.path,
                            "branch": w.branch,
                            "head": w.head,
                            "dirty": dirty,
                        })
                    })
                    .collect();
                return print_json(&json!({ "worktrees": list }));
            }
            for (w, dirty) in items {
                println!(
                    "{:<14} {}{}",
                    w.ticket().unwrap_or(""),
                    w.path.display(),
                    if dirty { "  (uncommitted changes)" } else { "" }
                );
            }
            Ok(())
        }
        WorktreeCmd::Remove {
            ticket,
            force,
            repo,
            json,
        } => {
            let dir = repo_dir(repo)?;
            let removed = worktree::remove(&dir, &ticket, force)?;
            if json {
                return print_json(&json!({
                    "ticket": ticket,
                    "path": removed.path,
                    "branch": removed.branch,
                }));
            }
            println!("removed {} (branch kept)", removed.path.display());
            Ok(())
        }
    }
}
