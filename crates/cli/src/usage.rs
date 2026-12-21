//! `kiln usage`: token usage from the agents' transcripts (schema: docs/CLI.md).

use anyhow::Result;
use clap::Args;
use kiln_core::Dirs;
use kiln_core::attention::AttentionCache;
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::{Periods, Tokens, UsageStore, format_tokens};
use serde_json::{Value, json};

use crate::tickets::{Session, print_json, stamp};

#[derive(Args)]
pub struct UsageArgs {
    #[arg(long)]
    json: bool,
}

fn tokens_json(t: &Tokens) -> Value {
    json!({
        "input": t.input, "output": t.output,
        "cache_creation": t.cache_creation, "cache_read": t.cache_read,
        "total": t.total(),
    })
}

fn periods_json(p: &Periods) -> Value {
    json!({
        "today": tokens_json(&p.today),
        "window": tokens_json(&p.window),
        "week": tokens_json(&p.week),
    })
}

pub fn run(s: &mut Session, dirs: &Dirs, args: UsageArgs) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let now = OffsetDateTime::now_utc();
    let sessions = s.index.sessions()?;
    let mut attention = AttentionCache::default();
    attention.refresh(dirs, &sessions, now);
    let mut store = UsageStore::load(&dirs.usage_file());
    store.refresh_all(&attention.states());
    store.prune(now);
    // The cache is a convenience: a read-only data folder must not fail the command.
    let _ = store.save(&dirs.usage_file());
    let report = store.report(now);
    if args.json {
        let window = match report.window {
            Some((a, b)) => json!({"start": stamp(a)?, "end": stamp(b)?}),
            None => Value::Null,
        };
        let sessions = report
            .sessions
            .iter()
            .map(|u| {
                let mut v = periods_json(&u.periods);
                v["session"] = json!(u.session);
                v
            })
            .collect::<Vec<_>>();
        return print_json(&json!({
            "now": stamp(report.now)?,
            "window": window,
            "total": periods_json(&report.total),
            "sessions": sessions,
        }));
    }
    let line = |label: &str, p: &Periods| {
        format!(
            "{label:<10} today {:>7}  5h {:>7}  7d {:>7}",
            format_tokens(p.today.total()),
            format_tokens(p.window.total()),
            format_tokens(p.week.total()),
        )
    };
    println!("{}", line("total", &report.total));
    for u in &report.sessions {
        println!(
            "{}",
            line(kiln_core::session::short_id(&u.session), &u.periods)
        );
    }
    if let Some((a, b)) = report.window {
        println!("window     {} to {}", stamp(a)?, stamp(b)?);
    }
    Ok(())
}
