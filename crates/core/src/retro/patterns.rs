//! The patterns the retro records hold, counted over all of them. A pattern is a finding's kind
//! and normal form; how often it was seen comes from the facts of every record. No model is
//! asked, and the counts can be rebuilt from the records at any time.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::Facts;
use super::score::Kind;
use super::store::RetroRecord;
use crate::session::SessionRecord;
use crate::settings;

/// Tokens taken for one occurrence of a pattern that the facts give no size for.
const NOMINAL_TOKENS: u64 = 1_000;

/// One Session a pattern was seen in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sighting {
    pub session: String,
    /// The main checkout, or the folder outside a repository; `None` when this computer does
    /// not know the Session or the folder is gone.
    pub project: Option<String>,
    /// When the Session ended, else when it was read.
    pub at: OffsetDateTime,
    pub times: u64,
    /// About what it cost, in tokens.
    pub tokens: u64,
}

/// What was seen of a pattern in some span of time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    pub times: u64,
    pub sessions: u64,
    pub tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub kind: Kind,
    pub form: String,
    /// What the newest finding proposed.
    pub action: String,
    /// Oldest first.
    pub sightings: Vec<Sighting>,
}

/// The name of a kind as records and cards have it.
pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Script => "script",
        Kind::Skill => "skill",
        Kind::Hook => "hook",
        Kind::Rule => "rule",
        Kind::Model => "model",
        Kind::Tool => "tool",
        Kind::Workflow => "workflow",
    }
}

impl Pattern {
    /// What says "the same pattern".
    pub fn key(&self) -> String {
        format!("{}:{}", kind_name(self.kind), self.form)
    }

    /// The sightings at `from` or later.
    pub fn since(&self, from: OffsetDateTime) -> impl Iterator<Item = &Sighting> {
        self.sightings.iter().filter(move |s| s.at >= from)
    }

    pub fn seen(&self, from: OffsetDateTime) -> Seen {
        self.since(from).fold(Seen::default(), |mut seen, s| {
            seen.times += s.times;
            seen.sessions += 1;
            seen.tokens += s.tokens;
            seen
        })
    }

    pub fn total(&self) -> Seen {
        self.seen(OffsetDateTime::UNIX_EPOCH)
    }

    pub fn projects(&self) -> BTreeSet<&str> {
        self.sightings
            .iter()
            .filter_map(|s| s.project.as_deref())
            .collect()
    }

    /// Whether what was seen at `from` or later, and within the last `days`, is worth a card.
    pub fn enough(
        &self,
        limits: &settings::Retro,
        now: OffsetDateTime,
        from: Option<OffsetDateTime>,
    ) -> bool {
        let window = now - Duration::days(i64::from(limits.days));
        let seen = self.seen(from.map_or(window, |f| f.max(window)));
        seen.times >= u64::from(limits.times) && seen.sessions >= u64::from(limits.sessions)
    }
}

fn flat(form: &str) -> String {
    form.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How often the facts show `form` and about what that cost. `flagged` says that a finding of
/// this Session named it, which is all that can be said of the facts every Session has.
fn measure(form: &str, facts: &Facts, flagged: bool) -> Option<(u64, u64)> {
    let same = |other: &str| flat(other) == form;
    if let Some(c) = facts.commands.iter().find(|c| same(&c.form)) {
        return Some((c.runs, c.output_chars / 4));
    }
    if let Some(s) = facts
        .sequences
        .iter()
        .find(|s| same(&s.commands.join(" ; ")))
    {
        let each: u64 = s
            .commands
            .iter()
            .filter_map(|form| facts.commands.iter().find(|c| c.form == *form))
            .map(|c| c.output_chars / c.runs.max(1) / 4)
            .sum();
        return Some((s.count, each * s.count));
    }
    let repaired: u64 = facts
        .repairs
        .iter()
        .filter(|r| same(&r.failed) || same(&r.fixed))
        .map(|r| r.count)
        .sum();
    let files: u64 = facts
        .reads
        .iter()
        .filter(|f| same(&f.file))
        .map(|f| f.count)
        .chain(
            facts
                .rewrites
                .iter()
                .filter(|f| same(&f.file))
                .map(|f| f.whole + f.script),
        )
        .sum();
    let tools = facts.asked.get(form).unwrap_or(&0) + facts.refused.get(form).unwrap_or(&0);
    let counted = [repaired, files, tools].into_iter().max().unwrap_or(0);
    if counted > 0 {
        return Some((counted, counted * NOMINAL_TOKENS));
    }
    match form {
        "corrections" if facts.corrections > 0 => {
            return Some((facts.corrections, facts.corrections * NOMINAL_TOKENS));
        }
        "expired_caches" if facts.expired_caches.count > 0 => {
            return Some((facts.expired_caches.count, facts.expired_caches.tokens));
        }
        _ => {}
    }
    if !flagged {
        return None;
    }
    let tokens = match form {
        "context" => facts.context.highest,
        "thinking" => facts.output.thinking,
        _ => facts
            .usage
            .iter()
            .filter(|u| same(&u.model))
            .map(|u| {
                let t = u.tokens;
                t.input + t.cache_write + t.cache_read + t.output
            })
            .sum(),
    };
    Some((1, tokens.max(NOMINAL_TOKENS)))
}

/// Every pattern that a finding of `records` names, the most expensive first. `sessions` are
/// those this computer knows; they give the project and the date.
pub fn count(records: &[RetroRecord], sessions: &[SessionRecord]) -> Vec<Pattern> {
    let known: HashMap<&str, &SessionRecord> =
        sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let mut projects: HashMap<&str, Option<String>> = HashMap::new();
    let mut dated: Vec<(&RetroRecord, OffsetDateTime, Option<String>)> = records
        .iter()
        .filter_map(|r| {
            let session = known.get(r.session.as_str());
            let at = session
                .and_then(|s| s.ended_at)
                .or_else(|| OffsetDateTime::parse(&r.read, &Rfc3339).ok())?;
            let project = session.and_then(|s| {
                projects
                    .entry(s.cwd.as_str())
                    .or_insert_with(|| crate::proposals::project_of(&s.cwd))
                    .clone()
            });
            Some((r, at, project))
        })
        .collect();
    dated.sort_by(|a, b| (a.1, &a.0.session).cmp(&(b.1, &b.0.session)));

    let mut named: BTreeMap<String, (Kind, String, String, BTreeSet<&str>)> = BTreeMap::new();
    for (record, ..) in &dated {
        for finding in &record.findings {
            let form = flat(&finding.pattern);
            let entry = named
                .entry(format!("{}:{form}", kind_name(finding.kind)))
                .or_insert_with(|| (finding.kind, form, String::new(), BTreeSet::new()));
            entry.2.clone_from(&finding.action);
            entry.3.insert(&record.session);
        }
    }
    let mut out: Vec<Pattern> = named
        .into_values()
        .map(|(kind, form, action, flagged)| {
            let sightings = dated
                .iter()
                .filter_map(|(r, at, project)| {
                    let flagged = flagged.contains(r.session.as_str());
                    let (times, tokens) = measure(&form, &r.facts, flagged)?;
                    Some(Sighting {
                        session: r.session.clone(),
                        project: project.clone(),
                        at: *at,
                        times,
                        tokens,
                    })
                })
                .collect();
            Pattern {
                kind,
                form,
                action,
                sightings,
            }
        })
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.total().tokens));
    out
}
