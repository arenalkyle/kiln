//! Session commands: list, show, events (schema: docs/CLI.md).

use std::collections::BTreeMap;

use anyhow::Result;
use clap::Subcommand;
use kiln_core::Dirs;
use kiln_core::activity::context_for;
use kiln_core::checks::{CheckRun, Outcome};
use kiln_core::digest::{DigestCache, DigestTracker};
use kiln_core::events::{Entry, HookKind, Record, format_ts, read_log};
use kiln_core::session::{Binding, SessionRecord, short_id};
use kiln_core::warnings::Warning;
use serde_json::{Value, json};

use crate::tickets::{Session, opt_stamp, print_json, stamp};

#[derive(Subcommand)]
pub enum SessionCmd {
    /// List this Workspace's Sessions, newest first.
    List {
        #[arg(long)]
        json: bool,
    },
    /// One Session with a summary of its events (ID or unique ID prefix).
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Every event of a Session, in order.
    Events {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// The test, build and lint runs of a Session, newest first.
    Checks {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Destructive commands a Session ran, and what it shares with other live Sessions.
    Warnings {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// The agent's final message of a Session (what a result card shows).
    Result {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Append a Session's result to its Ticket's Working Doc (`results.md` for HTML or links).
    Attach {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

pub fn run(mut s: Session, dirs: &Dirs, cmd: SessionCmd) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    match cmd {
        SessionCmd::List { json } => list(&s, json),
        SessionCmd::Show { id, json } => show(&s, dirs, &id, json),
        SessionCmd::Events { id, json } => events(&s, dirs, &id, json),
        SessionCmd::Checks { id, json } => checks(&s, dirs, &id, json),
        SessionCmd::Warnings { id, json } => warnings(&s, dirs, &id, json),
        SessionCmd::Result { id, json } => result(&s, dirs, &id, json),
        SessionCmd::Attach { id, json } => attach(&s, dirs, &id, json),
    }
}

fn binding_text(b: &Binding) -> String {
    match b {
        Binding::Scratch => "Scratch".into(),
        other => format!("{} ({})", other.label(), other.kind()),
    }
}

fn session_json(r: &SessionRecord) -> Result<Value> {
    Ok(json!({
        "id": r.id,
        "state": r.state.as_str(),
        "binding": r.binding.to_json(),
        "workspace": r.workspace,
        "cwd": r.cwd,
        "agent": r.agent,
        "branch": r.branch,
        "terminal": r.terminal,
        "started_at": stamp(r.started_at)?,
        "last_event_at": opt_stamp(r.last_event_at)?,
        "ended_at": opt_stamp(r.ended_at)?,
        "end_reason": r.end_reason,
        "exit_code": r.exit_code,
        "agent_session": r.agent_session,
        "events": r.events,
        "subagent_events": r.subagent_events,
        "prompts": r.prompts,
        "tools": r.tools,
        "skipped_lines": r.skipped_lines,
    }))
}

fn list(s: &Session, json: bool) -> Result<()> {
    let all = s.index.sessions()?;
    if json {
        let items = all.iter().map(session_json).collect::<Result<Vec<_>>>()?;
        return print_json(&json!({ "sessions": items }));
    }
    for r in &all {
        println!(
            "{:<20} {:<8} {:<20} {:>5} events  {}",
            r.id,
            r.state.as_str(),
            binding_text(&r.binding),
            r.events,
            stamp(r.started_at)?
        );
    }
    Ok(())
}

fn log_of(dirs: &Dirs, r: &SessionRecord) -> Result<kiln_core::events::Tail> {
    Ok(read_log(
        &dirs.events_dir().join(format!("{}.jsonl", r.id)),
    )?)
}

fn show(s: &Session, dirs: &Dirs, id: &str, json: bool) -> Result<()> {
    let r = s.index.session(id)?;
    let tail = log_of(dirs, &r)?;
    let mut by_type: BTreeMap<&str, u64> = BTreeMap::new();
    let mut tools: BTreeMap<String, u64> = BTreeMap::new();
    let mut first_prompt: Option<String> = None;
    for rec in &tail.records {
        if let Entry::Hook(h) = &rec.entry {
            *by_type.entry(h.kind.name()).or_default() += 1;
            if let (HookKind::PreTool { tool, .. }, false) = (&h.kind, h.subagent) {
                *tools.entry(tool.clone()).or_default() += 1;
            }
            if let (HookKind::UserPrompt { text }, None) = (&h.kind, &first_prompt) {
                first_prompt = Some(text.clone());
            }
        }
    }
    if json {
        let mut v = session_json(&r)?;
        if let Some(o) = v.as_object_mut() {
            o.insert(
                "summary".into(),
                json!({
                    "by_type": by_type,
                    "tools": tools,
                    "first_prompt": first_prompt,
                    "log_lines_skipped": tail.skipped,
                }),
            );
        }
        return print_json(&v);
    }
    println!("{}  {}", r.id, binding_text(&r.binding));
    println!("state:    {}", r.state.as_str());
    println!("cwd:      {}", r.cwd);
    if let Some(b) = &r.branch {
        println!("branch:   {b}");
    }
    println!("agent:    {}", r.agent);
    println!("started:  {}", stamp(r.started_at)?);
    if let Some(t) = r.ended_at {
        let reason = r.end_reason.as_deref().unwrap_or("");
        println!("ended:    {} ({reason})", stamp(t)?);
    }
    if let Some(c) = r.exit_code {
        println!("exit:     {c}");
    }
    if let Binding::External { url, .. } = &r.binding {
        println!("url:      {url}");
    }
    let counts: Vec<String> = by_type.iter().map(|(k, v)| format!("{k} {v}")).collect();
    println!("events:   {}", counts.join(", "));
    let used: Vec<String> = tools.iter().map(|(k, v)| format!("{k} {v}")).collect();
    if !used.is_empty() {
        println!("tools:    {}", used.join(", "));
    }
    if let Some(p) = first_prompt {
        println!("prompt:   {}", p.lines().next().unwrap_or(""));
    }
    if tail.skipped > 0 {
        println!("skipped:  {} unreadable log lines", tail.skipped);
    }
    Ok(())
}

fn event_json(rec: &Record) -> Value {
    match &rec.entry {
        Entry::Hook(h) => json!({
            "ts": format_ts(rec.ts),
            "source": "hook",
            "type": h.kind.name(),
            "subagent": h.subagent,
            "tool": h.kind.tool(),
            "summary": h.headline(),
            "raw": h.raw,
        }),
        Entry::Kiln(k) => json!({
            "ts": format_ts(rec.ts),
            "source": "kiln",
            "type": k.name(),
            "subagent": false,
            "tool": Value::Null,
            "summary": k.headline(),
            "raw": Value::Null,
        }),
    }
}

fn events(s: &Session, dirs: &Dirs, id: &str, json: bool) -> Result<()> {
    let r = s.index.session(id)?;
    let tail = log_of(dirs, &r)?;
    if json {
        let items: Vec<Value> = tail.records.iter().map(event_json).collect();
        return print_json(&json!({
            "session": r.id,
            "skipped": tail.skipped,
            "events": items,
        }));
    }
    for rec in &tail.records {
        let v = event_json(rec);
        let sub = if v["subagent"] == true { " [sub]" } else { "" };
        println!(
            "{}  {:<14}{sub} {}",
            v["ts"].as_str().unwrap_or(""),
            v["type"].as_str().unwrap_or(""),
            v["summary"].as_str().unwrap_or("")
        );
    }
    if tail.skipped > 0 {
        eprintln!("note: {} unreadable log lines skipped", tail.skipped);
    }
    Ok(())
}

fn check_json(run: &CheckRun) -> Result<Value> {
    Ok(json!({
        "started_at": stamp(run.started)?,
        "ended_at": opt_stamp(run.ended)?,
        "duration_ms": run.duration.map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
        "command": run.command,
        "kind": run.kind.as_str(),
        "scope": run.scope,
        "outcome": run.outcome.as_str(),
        "counts": run.counts.map(|c| json!({
            "passed": c.passed, "failed": c.failed, "skipped": c.skipped, "total": c.total(),
        })),
        "changed_after": run.changed_after,
        "subagent": run.subagent,
    }))
}

fn check_line(run: &CheckRun) -> String {
    let result = match (run.outcome, run.counts) {
        (Outcome::Pass, Some(c)) if c.total() == 0 => "0 tests ran".to_owned(),
        (Outcome::Pass, Some(c)) => format!("{}/{} pass", c.passed, c.total()),
        (Outcome::Fail, Some(c)) if c.failed > 0 => format!("{}/{} failed", c.failed, c.total()),
        (Outcome::Pass, None) => "pass".to_owned(),
        (Outcome::Fail, _) => "failed".to_owned(),
        (Outcome::Running, _) => "running".to_owned(),
        (Outcome::Stopped, _) => "stopped".to_owned(),
        (Outcome::Unseen, _) => "result not seen".to_owned(),
    };
    let changed = match run.changed_after {
        0 => String::new(),
        1 => "  (1 file changed since)".to_owned(),
        n => format!("  ({n} files changed since)"),
    };
    let command = run.command.split_whitespace().collect::<Vec<_>>().join(" ");
    format!(
        "{:<5} {:<16} {}{changed}  {command}",
        run.kind.as_str(),
        result,
        run.scope
    )
}

fn checks(s: &Session, dirs: &Dirs, id: &str, json: bool) -> Result<()> {
    let record = s.index.session(id)?;
    let (entries, skipped) = s.ws.checks();
    let root = context_for(&s.index, &record).root;
    let mut tracker = DigestTracker::new(&root, entries);
    tracker.refresh(&dirs.events_dir().join(format!("{}.jsonl", record.id)))?;
    let runs = tracker.digest().checks;
    if json {
        let items = runs.iter().map(check_json).collect::<Result<Vec<_>>>()?;
        return print_json(&json!({
            "session": record.id, "checks": items, "skipped_entries": skipped,
        }));
    }
    for entry in &skipped {
        eprintln!("skipped {entry}");
    }
    if runs.is_empty() {
        println!("no test, build or lint run seen");
    }
    for run in &runs {
        println!("{}", check_line(run));
    }
    Ok(())
}

fn warning_text(w: &Warning) -> String {
    w.text(|other| short_id(other).to_owned())
}

fn warning_json(w: &Warning) -> Result<Value> {
    Ok(json!({
        "id": w.id,
        "at": stamp(w.ts)?,
        "kind": w.kind.as_str(),
        "state": w.state.as_str(),
        "command": w.command,
        "other_session": w.kind.other(),
        "path": w.kind.path(),
        "subagent": w.subagent,
        "text": warning_text(w),
    }))
}

fn warnings(s: &Session, dirs: &Dirs, id: &str, json: bool) -> Result<()> {
    let record = s.index.session(id)?;
    let mut others = s.index.sessions()?;
    others.retain(|o| o.id != record.id && o.ended_at.is_none() && record.ended_at.is_none());
    let mut cache = DigestCache::default();
    let mut digest = Default::default();
    for r in others.iter().chain([&record]) {
        let root = context_for(&s.index, r).root;
        let log = dirs.events_dir().join(format!("{}.jsonl", r.id));
        digest = cache.refreshed(&r.id, &log, &root, &[])?.digest();
    }
    if json {
        let items = digest
            .warnings
            .iter()
            .map(warning_json)
            .collect::<Result<Vec<_>>>()?;
        return print_json(&json!({ "session": record.id, "warnings": items }));
    }
    if digest.warnings.is_empty() {
        println!("no warnings");
    }
    for w in &digest.warnings {
        println!("{}  {}", stamp(w.ts)?, warning_text(w));
    }
    Ok(())
}

fn result(s: &Session, dirs: &Dirs, id: &str, json: bool) -> Result<()> {
    let r = s.index.session(id)?;
    let log = dirs.events_dir().join(format!("{}.jsonl", r.id));
    let found = kiln_core::result::extract_from_log(&log);
    if json {
        return print_json(&json!({
            "session": r.id,
            "text": found.as_ref().map(|f| f.text.clone()),
            "source": found.as_ref().map(|f| f.source.as_str()),
            "facts": kiln_core::result::facts_for(&s.index, &r),
        }));
    }
    match found {
        Some(f) => {
            println!("{}", f.text);
            Ok(())
        }
        None => anyhow::bail!("Session {} left no final message", r.id),
    }
}

fn attach(s: &Session, dirs: &Dirs, id: &str, json: bool) -> Result<()> {
    let (a, _) = kiln_core::attach::attach_session(&s.index, dirs, id)?;
    if json {
        return print_json(&json!({
            "path": a.path,
            "created": a.created,
            "redirected": a.redirected,
            "already": a.already,
        }));
    }
    let what = if a.already {
        "already attached to"
    } else if a.redirected {
        "attached to (Working Doc is not markdown)"
    } else {
        "attached to"
    };
    println!("{what} {}", a.path.display());
    Ok(())
}
