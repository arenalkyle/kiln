//! `kiln retro`: scores of finished Sessions (schema: docs/CLI.md).

use std::collections::{HashMap, HashSet};

use anyhow::{Result, bail};
use clap::Subcommand;
use kiln_core::Dirs;
use kiln_core::error::Error;
use kiln_core::index::ListQuery;
use kiln_core::retro::score::plain;
use kiln_core::retro::store::{self, Retro, RetroRecord, Total};
use kiln_core::session::SessionRecord;
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::{UsageStore, format_cost, format_tokens};
use serde_json::{Value, json};

use crate::tickets::{Session, pref_id, print_json};

#[derive(Subcommand)]
pub enum RetroCmd {
    /// Read the waiting Sessions one at a time, or one ended Session now.
    Run {
        /// The Session (ID or unique prefix). Without it: every one that waits.
        session: Option<String>,
        /// Print the facts and call nothing.
        #[arg(long)]
        facts: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show a Session's score, or what a Ticket and its sub-Tickets add up to.
    Show {
        /// A Session (ID or unique prefix) or a Ticket ID.
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// List the Sessions that were read.
    List {
        #[arg(long)]
        json: bool,
    },
}

fn sum(t: &kiln_core::retro::TokenCounts) -> u64 {
    t.input + t.cache_write + t.cache_read + t.output
}

fn score(difficulty: Option<f64>) -> String {
    difficulty.map_or_else(|| "-".to_owned(), |d| format!("{d:.1}"))
}

fn print_record(r: &RetroRecord) {
    let total = store::add_up([r]);
    println!(
        "{}  {}  difficulty {}  {} tokens{}",
        plain(&r.session),
        plain(r.ticket.as_deref().unwrap_or("Scratch")),
        score(r.difficulty),
        format_tokens(sum(&total.tokens)),
        total
            .cost_micros
            .map_or_else(String::new, |c| format!("  {}", format_cost(c))),
    );
    match &r.summary {
        Some(summary) => println!("  {}", plain(summary)),
        None => println!("  no score: the answer did not fit the form"),
    }
    for f in &r.findings {
        let kind = serde_json::to_value(f.kind).unwrap_or_default();
        println!(
            "  [{}] {}: {}",
            kind.as_str().unwrap_or_default(),
            plain(&f.pattern),
            plain(&f.action)
        );
    }
}

fn print_spent(total: &Total) {
    println!(
        "Retro used {} tokens ({}) in {} calls",
        format_tokens(sum(&total.spent.tokens)),
        format_cost(total.spent.cost_micros),
        total.spent.calls
    );
}

/// The percentage of the 5-hour limit that Claude last reported, while that limit stands.
fn limit(dirs: &Dirs) -> Option<u32> {
    let now = OffsetDateTime::now_utc();
    let mut usage = UsageStore::load(&dirs.usage_file());
    usage.refresh_reported(&dirs.statusline_dir(), now);
    usage
        .report(now)
        .limits
        .five_hour
        .map(|l| l.used_percentage)
}

fn run_cmd(
    s: &Session,
    dirs: &Dirs,
    sessions: &[SessionRecord],
    session: Option<&str>,
    facts: bool,
    json: bool,
) -> Result<()> {
    let id = session
        .map(|text| s.index.session(text).map(|found| found.id))
        .transpose()?;
    let mut retro = Retro::new(&s.ws, dirs, &s.settings, sessions);
    if facts {
        if let Some(id) = id {
            return print_json(&serde_json::to_value(retro.input(&id)?.facts)?);
        }
        let mut all = Vec::new();
        for id in retro.waiting() {
            let facts = retro.input(&id)?.facts;
            all.push(json!({"session": id, "facts": facts}));
        }
        return print_json(&Value::Array(all));
    }
    let now = OffsetDateTime::now_utc;
    if let Some(id) = id {
        let record = retro.read(&id, now())?;
        if json {
            return print_json(&serde_json::to_value(&record)?);
        }
        print_record(&record);
        return Ok(());
    }
    let done = retro.run(now, || limit(dirs))?;
    if json {
        return print_json(&json!({
            "read": done.read,
            "waiting": done.waiting,
            "stopped": done.stopped,
        }));
    }
    done.read.iter().for_each(print_record);
    println!("{} read, {} waiting", done.read.len(), done.waiting);
    if let Some(why) = done.stopped {
        println!("stopped: {why}");
    }
    Ok(())
}

/// The records of the Ticket `id` and of the Tickets below it. A binding in this computer's
/// event log wins over the record's.
fn ticket_records(s: &Session, sessions: &[SessionRecord], id: &str) -> Result<Vec<RetroRecord>> {
    let tickets = s.index.list(&ListQuery::default())?;
    let mut ids: HashSet<String> = HashSet::from([id.to_ascii_lowercase()]);
    loop {
        let more: Vec<String> = tickets
            .iter()
            .filter(|t| {
                t.parent
                    .as_ref()
                    .is_some_and(|p| ids.contains(&p.to_string().to_ascii_lowercase()))
            })
            .map(|t| t.id.to_string().to_ascii_lowercase())
            .filter(|t| !ids.contains(t))
            .collect();
        if more.is_empty() {
            break;
        }
        ids.extend(more);
    }
    let bound: HashMap<&str, Option<&str>> = sessions
        .iter()
        .map(|s| (s.id.as_str(), s.binding.id()))
        .collect();
    let mut records = store::records(&s.ws);
    records.retain(|r| {
        bound
            .get(r.session.as_str())
            .copied()
            .unwrap_or(r.ticket.as_deref())
            .is_some_and(|t| ids.contains(&t.to_ascii_lowercase()))
    });
    Ok(records)
}

fn show(s: &Session, sessions: &[SessionRecord], text: &str, json: bool) -> Result<()> {
    let session = match s.index.session(text) {
        Ok(found) => Some(found.id),
        Err(Error::SessionNotFound(_)) => None,
        Err(e) => return Err(e.into()),
    };
    let one = match &session {
        Some(id) => store::record(&s.ws, id),
        None => store::records(&s.ws)
            .into_iter()
            .find(|r| r.session == text.trim()),
    };
    if let Some(record) = one {
        if json {
            return print_json(&serde_json::to_value(&record)?);
        }
        print_record(&record);
        return Ok(());
    }
    if let Some(id) = session {
        bail!("Session {id} has not been read");
    }
    let id = pref_id(s, text)?;
    let records = ticket_records(s, sessions, &id)?;
    let total = store::add_up(&records);
    if json {
        let mut v = serde_json::to_value(&total)?;
        v["ticket"] = json!(id);
        return print_json(&v);
    }
    println!(
        "{id}  {} Sessions read  difficulty {}  {} tokens{}",
        total.sessions,
        score(total.difficulty),
        format_tokens(sum(&total.tokens)),
        total
            .cost_micros
            .map_or_else(String::new, |c| format!("  {}", format_cost(c))),
    );
    records.iter().for_each(print_record);
    print_spent(&total);
    Ok(())
}

pub fn run(s: &mut Session, dirs: &Dirs, cmd: RetroCmd) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let sessions = s.index.sessions()?;
    match cmd {
        RetroCmd::Run {
            session,
            facts,
            json,
        } => run_cmd(s, dirs, &sessions, session.as_deref(), facts, json),
        RetroCmd::Show { id, json } => show(s, &sessions, &id, json),
        RetroCmd::List { json } => {
            let records = store::records(&s.ws);
            let total = store::add_up(&records);
            if json {
                return print_json(&json!({"sessions": records, "Retro": total.spent}));
            }
            records.iter().for_each(print_record);
            print_spent(&total);
            Ok(())
        }
    }
}
