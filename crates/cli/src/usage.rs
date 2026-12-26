//! `kiln usage`: the limits and cost Claude Code reports, and token usage from the agents'
//! transcripts (schema: docs/CLI.md).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use kiln_core::Dirs;
use kiln_core::accounts::{AccountName, First, account_names, claude_json, read_profile};
use kiln_core::attention::AttentionCache;
use kiln_core::error::Error;
use kiln_core::restore::is_conversation_id;
use kiln_core::savings;
use kiln_core::session::SessionRecord;
use kiln_core::settings::Account;
use kiln_core::ticket_usage::{ModelTokens, UsageCounter};
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::{
    Limit, ModelCost, Periods, Tokens, UsageReport, UsageStore, format_cost, format_tokens,
};
use serde_json::{Value, json};

use crate::tickets::{Session, pref_id, print_json, stamp};

#[derive(Subcommand)]
enum UsageCommand {
    /// Note a change that should save tokens, to compare what was used before and after it.
    Mark { name: String },
    /// Whether the marked changes saved anything, by project and difficulty.
    Savings {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct UsageArgs {
    #[command(subcommand)]
    command: Option<UsageCommand>,
    /// What the Sessions of a Ticket (or External ticket) used, all time.
    #[arg(long, conflicts_with = "session")]
    ticket: Option<String>,
    /// What one Session used, all time (ID or unique prefix).
    #[arg(long)]
    session: Option<String>,
    /// One account's part: `first`, or a name or ID from Settings.
    #[arg(long, conflicts_with_all = ["ticket", "session"])]
    account: Option<String>,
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

fn counts_json(models: &ModelTokens) -> Value {
    models
        .iter()
        .map(|(model, t)| (model.clone(), tokens_json(t)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn total_of(models: &ModelTokens) -> Tokens {
    let mut total = Tokens::default();
    for t in models.values() {
        total.input += t.input;
        total.output += t.output;
        total.cache_creation += t.cache_creation;
        total.cache_read += t.cache_read;
    }
    total
}

fn print_counts(models: &ModelTokens) {
    let line = |label: &str, t: &Tokens| {
        println!(
            "{label:<20} input {:>7}  output {:>7}  cache write {:>7}  cache read {:>7}",
            format_tokens(t.input),
            format_tokens(t.output),
            format_tokens(t.cache_creation),
            format_tokens(t.cache_read),
        );
    };
    line("total", &total_of(models));
    for (model, t) in models {
        line(model, t);
    }
}

/// At `let known = t.sessions > t.unrecorded;`: Nothing recorded is not zero.
fn ticket(
    s: &Session,
    dirs: &Dirs,
    sessions: &[SessionRecord],
    text: &str,
    json: bool,
) -> Result<()> {
    let id = pref_id(s, text)?;
    let t = UsageCounter::default().ticket_total(&s.ws, dirs, sessions, &id);
    let known = t.sessions > t.unrecorded;
    if json {
        return print_json(&json!({
            "ticket": id,
            "total": known.then(|| tokens_json(&t.total())),
            "models": counts_json(&t.models),
            "sessions": t.sessions,
            "unrecorded": t.unrecorded,
        }));
    }
    println!(
        "{id}  {} Sessions, {} not recorded",
        t.sessions, t.unrecorded
    );
    if known {
        print_counts(&t.models);
    } else {
        println!("not recorded");
    }
    Ok(())
}

/// At `Err(e @ Error::SessionNotFound(_)) =>`: A Session of another computer has its record only.
fn one_session(
    s: &Session,
    dirs: &Dirs,
    sessions: &[SessionRecord],
    text: &str,
    json: bool,
) -> Result<()> {
    let mut counter = UsageCounter::default();
    let (id, ticket, models) = match s.index.session(text) {
        Ok(found) => {
            let models = counter.session_total(&s.ws, dirs, sessions, &found.id);
            (found.id, found.binding.id().map(str::to_owned), models)
        }
        Err(e @ Error::SessionNotFound(_)) => {
            let id = text.trim();
            let models = is_conversation_id(id)
                .then(|| counter.session_total(&s.ws, dirs, sessions, id))
                .flatten();
            match models {
                Some(models) => (id.to_owned(), None, Some(models)),
                None => return Err(e.into()),
            }
        }
        Err(e) => return Err(e.into()),
    };
    if json {
        return print_json(&json!({
            "session": id,
            "ticket": ticket,
            "total": models.as_ref().map(|m| tokens_json(&total_of(m))),
            "models": models.as_ref().map(counts_json),
        }));
    }
    println!("{id}  {}", ticket.as_deref().unwrap_or("Scratch"));
    match &models {
        Some(models) => print_counts(models),
        None => println!("not recorded"),
    }
    Ok(())
}

fn savings_lines(report: &savings::Report) -> Vec<String> {
    let mut out = Vec::new();
    for change in &report.changes {
        out.push(format!("{}  {}", change.at, change.name));
        if change.groups.is_empty() {
            out.push(format!(
                "  Tickets 0 before, 0 after: {}",
                savings::NOT_ENOUGH
            ));
        }
        for g in &change.groups {
            out.push(format!("  {}, difficulty {}", g.project, g.difficulty));
            for (what, pair) in [("Tickets", &g.tickets), ("Sessions", &g.sessions)] {
                let counts = format!(
                    "    {what} {} before, {} after",
                    pair.before.count, pair.after.count
                );
                match (pair.before.mean, pair.after.mean) {
                    (Some(before), Some(after)) => {
                        out.push(counts);
                        out.push(format!("      before  {}", before.text()));
                        out.push(format!("      after   {}", after.text()));
                    }
                    _ => out.push(format!("{counts}: {}", savings::NOT_ENOUGH)),
                }
            }
        }
    }
    if out.is_empty() {
        out.push("No changes marked yet.".into());
    } else {
        out.push(format!(
            "{} Prices of {}.",
            savings::HINT,
            report.prices_date
        ));
    }
    out
}

fn saved(s: &mut Session, dirs: &Dirs, json: bool) -> Result<()> {
    let prefixes = &s.settings.external_prefixes;
    let report = savings::report(&s.ws, dirs, &mut s.index, prefixes)?;
    if json {
        return print_json(&serde_json::to_value(&report)?);
    }
    savings_lines(&report).iter().for_each(|l| println!("{l}"));
    Ok(())
}

/// At `let _ = store.save(&dirs.usage_file());`: The cache is a convenience: a read-only data
/// folder must not fail the command.
pub fn run(s: &mut Session, dirs: &Dirs, args: UsageArgs) -> Result<()> {
    match &args.command {
        Some(UsageCommand::Mark { name }) => {
            let mark = savings::mark(dirs, name)?;
            println!("{}  {}", mark.at, mark.name);
            return Ok(());
        }
        Some(UsageCommand::Savings { json }) => return saved(s, dirs, *json),
        None => {}
    }
    s.index.sync_sessions(dirs, &s.settings.external_prefixes)?;
    let now = OffsetDateTime::now_utc();
    let sessions = s.index.sessions()?;
    if let Some(id) = &args.ticket {
        return ticket(s, dirs, &sessions, id, args.json);
    }
    if let Some(id) = &args.session {
        return one_session(s, dirs, &sessions, id, args.json);
    }
    let mut attention = AttentionCache::default();
    attention.refresh(dirs, &sessions, now);
    let mut store = UsageStore::open(dirs);
    store.refresh_all(&attention.states());
    store.refresh_reported(&dirs.statusline_dir(), now);
    store.prune(now);
    let _ = store.save(&dirs.usage_file());
    let report = store.report(now);
    let further = &s.settings.accounts;
    let first = First::of_user(dirs, further, |k| std::env::var_os(k));
    let names = account_names(&s.settings, &|_| None, &|id| {
        claude_json(dirs, first.as_ref(), &s.settings, id)
            .map(|file| read_profile(&file))
            .unwrap_or_default()
    });
    if let Some(text) = &args.account {
        let part = report.of(account_id(text, further, &names, &report)?.as_deref());
        return if args.json {
            print_json(&report_json(&part)?)
        } else {
            print_report(&part)
        };
    }
    let mut ids: Vec<Option<&str>> = vec![None];
    ids.extend(further.iter().map(|a| Some(a.id.as_str())));
    for id in report.accounts.keys().map(Option::as_deref) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if args.json {
        let mut all = report_json(&report)?;
        let parts = ids
            .into_iter()
            .map(|id| {
                let mut part = report_json(&report.of(id))?;
                part["id"] = json!(id);
                part["name"] = json!(account_name(&names, id));
                Ok(part)
            })
            .collect::<Result<Vec<_>>>()?;
        all["accounts"] = parts.into();
        return print_json(&all);
    }
    if ids.len() == 1 {
        return print_report(&report);
    }
    for (at, id) in ids.into_iter().enumerate() {
        if at > 0 {
            println!();
        }
        println!("{}", account_name(&names, id));
        print_report(&report.of(id))?;
    }
    Ok(())
}

fn account_name(names: &[AccountName], id: Option<&str>) -> String {
    names
        .iter()
        .find(|n| n.id.as_deref() == id)
        .map_or_else(|| "A removed account".to_owned(), |n| n.name.clone())
}

/// The account `--account` names: `first`, a name or ID from Settings, or the ID of a removed
/// account that still has usage.
fn account_id(
    text: &str,
    further: &[Account],
    names: &[AccountName],
    report: &UsageReport,
) -> Result<Option<String>> {
    if text == "first" {
        return Ok(None);
    }
    if further.iter().any(|a| a.id == text) {
        return Ok(Some(text.to_owned()));
    }
    let mut found: BTreeSet<Option<String>> = further
        .iter()
        .filter(|a| a.name == text)
        .map(|a| Some(a.id.clone()))
        .collect();
    found.extend(
        names
            .iter()
            .filter(|n| n.name == text)
            .map(|n| n.id.clone()),
    );
    let id = Some(text.to_owned());
    if report.accounts.contains_key(&id) {
        found.insert(id);
    }
    if found.len() > 1 {
        let matches: Vec<String> = found
            .iter()
            .map(|id| {
                let shown = account_name(names, id.as_deref());
                format!("`{}` ({shown})", id.as_deref().unwrap_or("first"))
            })
            .collect();
        bail!(
            "`{text}` fits more than one account: {}; give the ID of one",
            matches.join(", ")
        );
    }
    match found.pop_first() {
        Some(id) => Ok(id),
        None => bail!("no account `{text}`: give `first`, or a name or ID from Settings"),
    }
}

fn report_json(report: &UsageReport) -> Result<Value> {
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
    Ok(json!({
        "now": stamp(report.now)?,
        "window": window,
        "total": periods_json(&report.total),
        "models": total_models_json(report),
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
    }))
}

fn print_report(report: &UsageReport) -> Result<()> {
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
