//! What Claude Code itself reports, read from the statusline snapshots `kiln-hook statusline`
//! keeps (docs/FORMATS.md, "Statusline snapshots"): the 5-hour, 7-day and spend-limit
//! percentages, and its own cost estimate. No plan setting: whatever is reported is shown.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

const DAY: i64 = 86_400;
const WEEK: i64 = super::WEEK_DAYS * DAY;
/// The windows of `rate_limits`, with how long a reading stands when no reset time came with it.
const WINDOWS: [(&str, i64); 3] = [
    ("five_hour", 5 * 3600),
    ("seven_day", WEEK),
    ("spend_limit", 31 * DAY),
];

/// One reported limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    /// Rounded; a spend limit can pass 100.
    pub used_percentage: u32,
    /// Unix seconds.
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    pub five_hour: Option<Limit>,
    pub seven_day: Option<Limit>,
    pub spend: Option<Limit>,
}

/// The money behind a spend limit, when the gateway reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendAmount {
    pub used_micros: u64,
    pub limit_micros: u64,
    /// `daily`, `weekly` or `monthly`.
    pub period: Option<String>,
}

/// What a Session's latest statusline input says about it. Every field may be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionStatus {
    /// The model's display name.
    pub model: Option<String>,
    /// Its ID, as [`super::UsageReport::models`] names it.
    pub model_id: Option<String>,
    /// How full the context window is.
    pub context_percentage: Option<u32>,
    /// The tokens in the context: what the last response read, cached or not.
    pub context_tokens: Option<u64>,
    /// The model's ID with its context suffix, as `--model` takes it.
    pub model_arg: Option<String>,
    /// Claude Code's estimate for this session, in micro-dollars.
    pub cost_micros: Option<u64>,
    pub lines_added: Option<u64>,
    pub lines_removed: Option<u64>,
    /// The main conversation's prompt cache; `None` when not reported or not in use.
    pub cache: Option<PromptCache>,
}

/// `prompt_cache` of the statusline input
/// (<https://code.claude.com/docs/en/statusline>, "Prompt cache fields").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptCache {
    /// Unix seconds; `None` when the last response reported no cache tokens.
    pub expires_at: Option<i64>,
    /// The cache lives an hour, not five minutes.
    pub hour: bool,
}

/// At `let observed = …`: Caching off, or a provider that does not report it: nothing to count
/// down.
fn cache_of(payload: &Value) -> Option<PromptCache> {
    let cache = payload.get("prompt_cache")?.as_object()?;
    let expires_at = cache.get("expires_at").and_then(Value::as_i64);
    let observed = cache.get("caching_observed").and_then(Value::as_bool);
    if expires_at.is_none() && (observed == Some(false) || !cache.contains_key("warm")) {
        return None;
    }
    Some(PromptCache {
        expires_at,
        hour: cache.get("ttl").and_then(Value::as_str) == Some("1h"),
    })
}

fn status_of(payload: &Value) -> SessionStatus {
    let get = |a: &str, b: &str| payload.get(a).and_then(|v| v.get(b));
    let count = |a, b| get(a, b).and_then(Value::as_u64);
    SessionStatus {
        model: get("model", "display_name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        model_id: super::model_id(get("model", "id").and_then(Value::as_str)),
        context_percentage: number(get("context_window", "used_percentage")).map(percent),
        context_tokens: get("context_window", "current_usage")
            .and_then(Value::as_object)
            .map(|usage| {
                [
                    "input_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                ]
                .iter()
                .filter_map(|k| usage.get(*k).and_then(Value::as_u64))
                .fold(0, u64::saturating_add)
            }),
        model_arg: get("model", "id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        cost_micros: number(get("cost", "total_cost_usd")).map(micros),
        lines_added: count("cost", "total_lines_added"),
        lines_removed: count("cost", "total_lines_removed"),
        cache: cache_of(payload),
    }
}

/// Saturating: display only.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn percent(x: f64) -> u32 {
    x.round() as u32
}

/// Saturating: display only.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn micros(usd: f64) -> u64 {
    (usd * 1e6).round() as u64
}

/// Claude Code's cost estimate, in millionths of a US dollar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cost {
    pub today: u64,
    pub week: u64,
}

/// One model's share of the estimate, in millionths of a US dollar. Approximate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelCost {
    pub today: u64,
    /// In the current 5-hour window.
    pub window: u64,
    pub week: u64,
}

/// An increase of a session's cost.
#[derive(Debug, Clone)]
struct Increase {
    /// Unix seconds.
    ts: i64,
    micros: u64,
    /// The model of that reading.
    model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    /// Unix milliseconds of the snapshot.
    at: i64,
    limit: Limit,
}

#[derive(Debug, Clone, Default)]
struct Spend {
    /// The session's running total at `at`, in micro-dollars.
    total: u64,
    at: i64,
    /// What was spent since the reading before, one per reading that grew.
    samples: Vec<Increase>,
    /// The account of the Session that reported it; empty is the first.
    account: String,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Reported {
    /// By account (empty is the first), then by window.
    limits: BTreeMap<String, BTreeMap<String, Reading>>,
    /// By Claude Code session ID: its cost counts up from 0 per session.
    costs: BTreeMap<String, Spend>,
    /// By Kiln Session ID. Not saved: the snapshots are read again after a restart.
    pub(super) sessions: BTreeMap<String, SessionStatus>,
    /// By account: when it was read, in Unix milliseconds. Not saved either.
    spend_amount: BTreeMap<String, (i64, SpendAmount)>,
}

/// Dollars or percent as reported: finite and not negative.
fn number(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|x| x.is_finite() && *x >= 0.0)
}

impl Reported {
    /// Folds in one snapshot line. Returns whether anything changed.
    ///
    /// At `let delta = …`: A smaller total is a count that started over.
    fn ingest(&mut self, at: i64, payload: &Value, account: &str) -> bool {
        let mut changed = false;
        for (name, _) in WINDOWS {
            let Some(window) = payload.get("rate_limits").and_then(|r| r.get(name)) else {
                continue;
            };
            let Some(used) = number(window.get("used_percentage")) else {
                continue;
            };
            let reading = Reading {
                at,
                limit: Limit {
                    used_percentage: percent(used),
                    resets_at: window.get("resets_at").and_then(Value::as_i64),
                },
            };
            let mine = self.limits.entry(account.to_owned()).or_default();
            if mine.get(name).is_none_or(|old| at > old.at) {
                mine.insert(name.into(), reading);
                changed = true;
            }
        }
        let spend = payload
            .get("rate_limits")
            .and_then(|r| r.get("spend_limit"));
        let usd = |k| number(spend.and_then(|s| s.get(k))).map(micros);
        if let (Some(used_micros), Some(limit_micros)) = (usd("used_usd"), usd("limit_usd"))
            && self
                .spend_amount
                .get(account)
                .is_none_or(|(old, _)| at >= *old)
        {
            let amount = SpendAmount {
                used_micros,
                limit_micros,
                period: spend
                    .and_then(|s| s.get("period"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            };
            self.spend_amount.insert(account.to_owned(), (at, amount));
        }
        let session = payload.get("session_id").and_then(Value::as_str);
        let cost = number(payload.get("cost").and_then(|c| c.get("total_cost_usd")));
        if let (Some(session), Some(usd)) = (session, cost) {
            let total = micros(usd);
            let spend = self.costs.entry(session.to_owned()).or_default();
            if at > spend.at {
                let delta = total.checked_sub(spend.total).unwrap_or(total);
                if delta > 0 {
                    let model = payload.get("model").and_then(|m| m.get("id"));
                    spend.samples.push(Increase {
                        ts: at / 1000,
                        micros: delta,
                        model: super::model_id(model.and_then(Value::as_str)),
                    });
                }
                spend.total = total;
                spend.at = at;
                account.clone_into(&mut spend.account);
                changed = true;
            }
        }
        changed
    }

    /// Reads the snapshots in `dir`, oldest first, and removes those older than a week.
    /// `account_of` gives a Kiln Session's account (empty is the first).
    pub(super) fn refresh(
        &mut self,
        dir: &Path,
        now: OffsetDateTime,
        account_of: &mut dyn FnMut(&str) -> String,
    ) -> bool {
        let Ok(entries) = fs::read_dir(dir) else {
            return false;
        };
        let cut = (now.unix_timestamp() - WEEK) * 1000;
        let mut found = Vec::new();
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let Some(line) = fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            else {
                continue;
            };
            let at = line
                .get("ts")
                .and_then(Value::as_str)
                .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
                .and_then(|t| i64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok());
            match at {
                Some(at) if at >= cut => found.push((at, line)),
                Some(_) => {
                    let _ = fs::remove_file(&path);
                }
                None => {}
            }
        }
        found.sort_by_key(|(at, _)| *at);
        let mut changed = false;
        for (at, line) in found {
            if let Some(payload) = line.get("payload") {
                let session = line.get("session").and_then(Value::as_str);
                let account = session.map(&mut *account_of).unwrap_or_default();
                changed |= self.ingest(at, payload, &account);
                if let Some(session) = session {
                    let status = status_of(payload);
                    self.sessions.insert(session.to_owned(), status);
                }
            }
        }
        changed
    }

    /// At `self.costs`: Kept a day longer than the snapshots, so that none of them is counted
    /// twice.
    pub(super) fn prune(&mut self, now: OffsetDateTime) {
        let cut = now.unix_timestamp() - WEEK;
        for spend in self.costs.values_mut() {
            spend.samples.retain(|i| i.ts >= cut);
        }
        self.costs
            .retain(|_, s| !s.samples.is_empty() || s.at / 1000 >= cut - DAY);
    }

    /// The limits that still stand at `now`.
    pub(super) fn limits(&self, now: i64, account: &str) -> Limits {
        let get = |(name, stands): (&str, i64)| {
            let r = self.limits.get(account)?.get(name)?;
            let until = r.limit.resets_at.unwrap_or(r.at / 1000 + stands);
            (now < until).then_some(r.limit)
        };
        let [five_hour, seven_day, spend] = WINDOWS.map(get);
        Limits {
            five_hour,
            seven_day,
            spend,
        }
    }

    /// The money of the spend limit; only while that limit stands.
    pub(super) fn spend_amount(&self, now: i64, account: &str) -> Option<SpendAmount> {
        self.limits(now, account).spend?;
        self.spend_amount.get(account).map(|(_, a)| a.clone())
    }

    /// The accounts a limit or cost is kept for.
    pub(super) fn accounts(&self) -> impl Iterator<Item = &str> {
        self.limits
            .keys()
            .chain(self.costs.values().map(|s| &s.account))
            .map(String::as_str)
    }

    /// `only` one account's, or all.
    pub(super) fn cost(&self, now: i64, only: Option<&str>) -> Cost {
        let today_from = now - now.rem_euclid(DAY);
        let mut cost = Cost::default();
        for i in self.increases(now, only) {
            cost.week += i.micros;
            if i.ts >= today_from {
                cost.today += i.micros;
            }
        }
        cost
    }

    /// The same estimate by model; `window` is the current 5-hour window.
    pub(super) fn model_costs(
        &self,
        now: i64,
        window: Option<(i64, i64)>,
        only: Option<&str>,
    ) -> BTreeMap<String, ModelCost> {
        let today_from = now - now.rem_euclid(DAY);
        let mut costs: BTreeMap<String, ModelCost> = BTreeMap::new();
        for i in self.increases(now, only) {
            let model = i.model.as_deref().unwrap_or(super::UNKNOWN_MODEL);
            let cost = costs.entry(model.to_owned()).or_default();
            cost.week += i.micros;
            if i.ts >= today_from {
                cost.today += i.micros;
            }
            if window.is_some_and(|(a, b)| i.ts >= a && i.ts < b) {
                cost.window += i.micros;
            }
        }
        costs
    }

    /// The increases of the last 7 days.
    fn increases<'a>(
        &'a self,
        now: i64,
        only: Option<&'a str>,
    ) -> impl Iterator<Item = &'a Increase> {
        self.costs
            .values()
            .filter(move |s| only.is_none_or(|a| s.account == a))
            .flat_map(|s| &s.samples)
            .filter(move |i| i.ts >= now - WEEK && i.ts <= now)
    }

    /// The `limits` (the first account's), `account_limits` (the others') and `costs` keys of
    /// `usage.json`.
    pub(super) fn save(&self) -> (Value, Value, Value) {
        let windows = |of: &BTreeMap<String, Reading>| {
            of.iter()
                .map(|(k, r)| {
                    let row = json!([r.at, r.limit.used_percentage, r.limit.resets_at]);
                    (k.clone(), row)
                })
                .collect::<serde_json::Map<_, _>>()
        };
        let limits = self.limits.get("").map(windows).unwrap_or_default();
        let others = self
            .limits
            .iter()
            .filter(|(account, _)| !account.is_empty())
            .map(|(account, of)| (account.clone(), Value::from(windows(of))))
            .collect::<serde_json::Map<_, _>>();
        let costs = self
            .costs
            .iter()
            .map(|(k, s)| {
                let samples: Vec<Value> = s
                    .samples
                    .iter()
                    .map(|i| json!([i.ts, i.micros, i.model]))
                    .collect();
                let mut row = json!({"total": s.total, "at": s.at, "samples": samples});
                if !s.account.is_empty() {
                    row["account"] = json!(s.account);
                }
                (k.clone(), row)
            })
            .collect::<serde_json::Map<_, _>>();
        (limits.into(), others.into(), costs.into())
    }

    pub(super) fn load(doc: &Value) -> Self {
        let map = |k: &str| doc.get(k).and_then(Value::as_object).into_iter().flatten();
        let reading = |(k, row): (&String, &Value)| {
            let limit = Limit {
                used_percentage: u32::try_from(row.get(1)?.as_u64()?).ok()?,
                resets_at: row.get(2).and_then(Value::as_i64),
            };
            let at = row.get(0)?.as_i64()?;
            Some((k.clone(), Reading { at, limit }))
        };
        let mut limits: BTreeMap<String, BTreeMap<String, Reading>> = map("account_limits")
            .filter_map(|(account, of)| {
                let of = of.as_object()?.iter().filter_map(reading).collect();
                Some((account.clone(), of))
            })
            .collect();
        let first: BTreeMap<_, _> = map("limits").filter_map(reading).collect();
        if !first.is_empty() {
            limits.insert(String::new(), first);
        }
        let costs = map("costs")
            .filter_map(|(k, row)| {
                let samples = row
                    .get("samples")?
                    .as_array()?
                    .iter()
                    .filter_map(|s| {
                        Some(Increase {
                            ts: s.get(0)?.as_i64()?,
                            micros: s.get(1)?.as_u64()?,
                            model: super::model_id(s.get(2).and_then(Value::as_str)),
                        })
                    })
                    .collect();
                let spend = Spend {
                    total: row.get("total")?.as_u64()?,
                    at: row.get("at")?.as_i64()?,
                    samples,
                    account: row
                        .get("account")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                };
                Some((k.clone(), spend))
            })
            .collect();
        Self {
            limits,
            costs,
            ..Self::default()
        }
    }
}
