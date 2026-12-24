//! `kiln activity`: what a Session read, edited, created, searched and ran (schema: docs/CLI.md).

use anyhow::Result;
use clap::Args;
use kiln_core::Dirs;
use kiln_core::activity::{
    ActivityEntry, ActivityTracker, FileActivity, apply_diff, by_file, context_for,
};
use kiln_core::git::report::{SessionDiff, session_diff};
use serde_json::{Value, json};

use crate::tickets::{Session, print_json, stamp};

#[derive(Args)]
pub struct ActivityArgs {
    /// Session ID or unique prefix.
    session: String,
    /// Group by file with read and edit counts instead of the chronological list.
    #[arg(long)]
    by_file: bool,
    #[arg(long)]
    json: bool,
}

fn entry_json(e: &ActivityEntry) -> Result<Value> {
    Ok(json!({
        "ts": stamp(e.ts)?,
        "last_ts": stamp(e.last_ts)?,
        "kind": e.kind.as_str(),
        "path": e.path,
        "detail": e.detail,
        "tool": e.tool,
        "subagent": e.subagent,
        "count": e.count,
    }))
}

fn file_json(f: &FileActivity) -> Result<Value> {
    Ok(json!({
        "path": f.path,
        "reads": f.reads,
        "edits": f.edits,
        "last_ts": stamp(f.last_ts)?,
        "last_kind": f.last_kind.as_str(),
        "subagent_only": f.subagent_only,
    }))
}

/// At `if let Ok(SessionDiff::Diff(d)) = …`: The diff tells a created file from an edited one; no
/// diff leaves the entries as logged.
pub fn run(s: &mut Session, dirs: &Dirs, args: ActivityArgs) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let record = s.index.session(&args.session)?;
    let mut tracker = ActivityTracker::new(context_for(&s.index, &record));
    tracker.refresh(&dirs.events_dir().join(format!("{}.jsonl", record.id)))?;
    let mut entries = tracker.entries().to_vec();
    if let Ok(SessionDiff::Diff(d)) = session_diff(&s.index, &record) {
        apply_diff(&mut entries, &d.files);
    }
    if args.by_file {
        let files = by_file(&entries);
        if args.json {
            let items = files.iter().map(file_json).collect::<Result<Vec<_>>>()?;
            return print_json(&json!({"session": record.id, "files": items}));
        }
        for f in &files {
            let sub = if f.subagent_only { " [sub]" } else { "" };
            println!(
                "{}  {:<8} read {} edit {}{sub}  {}",
                stamp(f.last_ts)?,
                f.last_kind.as_str(),
                f.reads,
                f.edits,
                f.path
            );
        }
        return Ok(());
    }
    if args.json {
        let items = entries.iter().map(entry_json).collect::<Result<Vec<_>>>()?;
        return print_json(&json!({"session": record.id, "entries": items}));
    }
    for e in &entries {
        let what = e.path.as_deref().or(e.detail.as_deref()).unwrap_or("");
        let times = if e.count > 1 {
            format!(" x{}", e.count)
        } else {
            String::new()
        };
        let sub = if e.subagent { " [sub]" } else { "" };
        println!(
            "{}  {:<8}{sub} {what}{times}",
            stamp(e.ts)?,
            e.kind.as_str()
        );
    }
    Ok(())
}
