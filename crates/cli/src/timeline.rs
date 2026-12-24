//! `kiln timeline`: what happened on a Ticket, over all its Sessions (schema: docs/CLI.md).

use anyhow::{Result, bail};
use clap::Args;
use kiln_core::Dirs;
use kiln_core::session::short_id;
use kiln_core::timeline::{TimelineEntry, TimelineKind, sessions_of, timeline};
use serde_json::{Value, json};

use crate::tickets::{Session, print_json, stamp};

#[derive(Args)]
pub struct TimelineArgs {
    /// Ticket ID or unique ID prefix, or an External ticket ID.
    #[arg(required_unless_present = "session")]
    ticket: Option<String>,
    /// Only this Session (ID or unique prefix).
    #[arg(long)]
    session: Option<String>,
    #[arg(long)]
    json: bool,
}

/// At `let found = s.index.resolve(&text);`: An External ticket without a stub is only known by its
/// Sessions.
pub fn run(s: &mut Session, dirs: &Dirs, args: TimelineArgs) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let one = match &args.session {
        Some(id) => Some(s.index.session(id)?),
        None => None,
    };
    let (ticket, sessions) = match args.ticket {
        Some(text) => {
            let found = s.index.resolve(&text);
            let id = found
                .as_ref()
                .map_or_else(|_| text.clone(), |t| t.id.to_string());
            let mut sessions = sessions_of(&s.index, &id)?;
            if sessions.is_empty() {
                found?;
            }
            if let Some(one) = one {
                sessions.retain(|r| r.id == one.id);
                if sessions.is_empty() {
                    bail!("Session {} is not bound to {id}", one.id);
                }
            }
            (Some(id), sessions)
        }
        None => (None, one.into_iter().collect()),
    };
    let (checks, _) = s.ws.checks();
    let got = timeline(&s.index, dirs, &checks, &sessions)?;
    let entries = &got.entries;
    for id in &got.unreadable {
        eprintln!(
            "warning: the event log of Session {} could not be read",
            short_id(id)
        );
    }
    if args.json {
        let items = entries.iter().map(entry_json).collect::<Result<Vec<_>>>()?;
        return print_json(&json!({
            "ticket": ticket,
            "entries": items,
            "unreadable": got.unreadable,
        }));
    }
    if entries.is_empty() {
        println!("no Sessions");
    }
    for e in entries {
        println!(
            "{}  {}  {}",
            stamp(e.ts)?,
            short_id(&e.session),
            text(&e.kind)
        );
    }
    Ok(())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn text(kind: &TimelineKind) -> String {
    match kind {
        TimelineKind::Started => "Session started".to_owned(),
        TimelineKind::Ended { reason } => match reason {
            Some(reason) => format!("Session ended ({reason})"),
            None => "Session ended".to_owned(),
        },
        TimelineKind::Prompt { text } => format!("prompt: {}", one_line(text)),
        TimelineKind::Edits { files } => match files.as_slice() {
            [file] => format!("edited {file}"),
            _ => format!("edited {} files: {}", files.len(), files.join(", ")),
        },
        TimelineKind::Check(run) => {
            format!("{}: {}", run.outcome.as_str(), one_line(&run.command))
        }
        TimelineKind::Commit { hash, subject } => {
            let mut out = "committed".to_owned();
            for part in [hash, subject].into_iter().flatten() {
                out.push(' ');
                out.push_str(part);
            }
            out
        }
        TimelineKind::Asked { title, .. } => format!("asked: {}", one_line(title)),
        TimelineKind::Answered { title, answer, .. } => {
            format!("answered: {} -> {}", one_line(title), one_line(answer))
        }
    }
}

fn entry_json(e: &TimelineEntry) -> Result<Value> {
    let (kind, mut v) = match &e.kind {
        TimelineKind::Started => ("session_started", json!({})),
        TimelineKind::Ended { reason } => ("session_ended", json!({"reason": reason})),
        TimelineKind::Prompt { text } => ("prompt", json!({"text": text})),
        TimelineKind::Edits { files } => ("edits", json!({"files": files})),
        TimelineKind::Check(run) => (
            "check",
            json!({
                "command": run.command,
                "check": run.kind.as_str(),
                "scope": run.scope,
                "outcome": run.outcome.as_str(),
            }),
        ),
        TimelineKind::Commit { hash, subject } => {
            ("commit", json!({"hash": hash, "subject": subject}))
        }
        TimelineKind::Asked { card, title } => {
            ("decision_asked", json!({"card": card, "title": title}))
        }
        TimelineKind::Answered {
            card,
            title,
            answer,
        } => (
            "decision_answered",
            json!({"card": card, "title": title, "answer": answer}),
        ),
    };
    v["ts"] = json!(stamp(e.ts)?);
    v["session"] = json!(e.session);
    v["terminal"] = json!(e.terminal);
    v["kind"] = json!(kind);
    Ok(v)
}
