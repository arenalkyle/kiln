//! `kiln usage`: the limits and cost Claude Code reports, and token usage from the agents'
//! transcripts (schema: docs/CLI.md).

use std::collections::BTreeMap;

use anyhow::Result;
use clap::Args;
use kiln_core::Dirs;
use kiln_core::attention::AttentionCache;
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::{
    Limit, ModelCost, Periods, Tokens, UsageReport, UsageStore, format_cost, format_tokens,
};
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
        "efficiency": t.efficiency(),
    })
}

#[allow(clippy::cast_precision_loss)]
fn dollars(micros: u64) -> f64 {
    micros as f64 / 1e6
}

fn periods_json(p: &Periods) -> Value {
    json!({
        "today": tokens_json(&p.today),
        "window": tokens_json(&p.window),
        "week": tokens_json(&p.week),
    })
}

fn models_json(models: &BTreeMap<String, Periods>) -> Value {
    models
        .iter()
        .map(|(model, p)| (model.clone(), periods_json(p)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// Every model with tokens or cost, each with its (approximate) cost.
fn total_models_json(report: &UsageReport) -> Value {
    let mut models = report.models.clone();
    for model in report.model_costs.keys() {
        models.entry(model.clone()).or_default();
    }
    let mut out = models_json(&models);
    for model in models.keys() {
        let c: ModelCost = report.model_costs.get(model).copied().unwrap_or_default();
        out[model.as_str()]["estimated_cost_usd"] = json!({
            "today": dollars(c.today), "window": dollars(c.window), "week": dollars(c.week),
        });
    }
    out
}

fn limit_json(limit: Option<Limit>) -> Result<Value> {
    let Some(l) = limit else {
        return Ok(Value::Null);
    };
    Ok(json!({"used_percentage": l.used_percentage, "resets_at": reset(l)?}))
}

fn reset(limit: Limit) -> Result<Option<String>> {
    limit
        .resets_at
        .and_then(|s| OffsetDateTime::from_unix_timestamp(s).ok())
        .map(stamp)
        .transpose()
}

pub fn run(s: &mut Session, dirs: &Dirs, args: UsageArgs) -> Result<()> {
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let now = OffsetDateTime::now_utc();
    let sessions = s.index.sessions()?;
    let mut attention = AttentionCache::default();
    attention.refresh(dirs, &sessions, now);
    let mut store = UsageStore::load(&dirs.usage_file());
    store.refresh_all(&attention.states());
    store.refresh_reported(&dirs.statusline_dir(), now);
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
                v["models"] = models_json(&u.models);
                v
            })
            .collect::<Vec<_>>();
        return print_json(&json!({
            "now": stamp(report.now)?,
            "window": window,
            "total": periods_json(&report.total),
            "models": total_models_json(&report),
            "sessions": sessions,
            "summary": report.has_content().then(|| report.compact()),
            "limits": {
                "five_hour": limit_json(report.limits.five_hour)?,
                "seven_day": limit_json(report.limits.seven_day)?,
                "spend_limit": limit_json(report.limits.spend)?,
            },
            "estimated_cost_usd": {
                "today": dollars(report.cost.today),
                "week": dollars(report.cost.week),
            },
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
    if report.has_content() {
        println!("{}", report.compact());
    }
    for (name, limit) in [
        ("5h", report.limits.five_hour),
        ("7d", report.limits.seven_day),
        ("spend", report.limits.spend),
    ] {
        if let Some(l) = limit
            && let Some(at) = reset(l)?
        {
            println!("{name:<10} resets {at}");
        }
    }
    if report.cost.week > 0 {
        println!(
            "cost (est) today {}  7d {}",
            format_cost(report.cost.today),
            format_cost(report.cost.week)
        );
    }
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
