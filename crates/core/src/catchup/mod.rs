//! Catch-up brief, step one (10.1): the facts of everything since the user last looked, grouped
//! by theme, decisions and failures first. Deterministic and agent-free: [`compose`] is a pure
//! function of what [`gather`] read. Rules: `docs/CLI.md`, "Catch-up". The last-viewed mark is in
//! `state`.

mod cards;
mod state;
pub mod summary;
#[cfg(test)]
mod tests;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::Value;
use time::{Duration, OffsetDateTime};

pub use cards::{BriefCard, MAX_CARDS, end_of_day_since};
pub use state::{VIEWED_VERSION, last_viewed, mark_viewed};

use crate::cards::{Card, CardKind, CardStore, visible_cards};
use crate::dirs::Dirs;
use crate::error::Result;
use crate::events::SnapKind;
use crate::git::diff::{self, FileChange};
use crate::index::{Index, ListQuery};
use crate::result;
use crate::review::cards::INFO_META;
use crate::session::{Binding, SessionRecord, SessionState, short_id, workspace_key_of};
use crate::ticket::{State, Ticket};

/// How far back the first brief goes, when nothing was marked viewed yet.
pub const FIRST_VIEW_DAYS: i64 = 7;
/// Longest `detail` of a fact, in characters.
pub const DETAIL_CHARS: usize = 2000;
/// Most file paths listed per fact.
pub const MAX_FILES: usize = 50;
/// Most comments quoted in one comment fact (the newest).
const MAX_COMMENTS: usize = 5;

/// How urgent a fact is. The order is the reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    /// Needs the user's call.
    Decision,
    Failure,
    /// Work that finished.
    Done,
    Info,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Failure => "failure",
            Self::Done => "done",
            Self::Info => "info",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FactKind {
    DecisionOpen,
    SessionFailed,
    ReviewFailed,
    SessionFinished,
    TicketClosed,
    DecisionResolved,
    SessionRunning,
    TicketCreated,
    TicketComments,
    InfoCard,
}

impl FactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DecisionOpen => "decision_open",
            Self::SessionFailed => "session_failed",
            Self::ReviewFailed => "review_failed",
            Self::SessionFinished => "session_finished",
            Self::TicketClosed => "ticket_closed",
            Self::DecisionResolved => "decision_resolved",
            Self::SessionRunning => "session_running",
            Self::TicketCreated => "ticket_created",
            Self::TicketComments => "ticket_comments",
            Self::InfoCard => "info_card",
        }
    }

    pub fn category(self) -> Category {
        match self {
            Self::DecisionOpen => Category::Decision,
            Self::SessionFailed | Self::ReviewFailed => Category::Failure,
            Self::SessionFinished | Self::TicketClosed => Category::Done,
            _ => Category::Info,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub kind: FactKind,
    pub at: OffsetDateTime,
    /// False only for an open decision that was already there at the last view.
    pub new: bool,
    pub title: String,
    pub detail: Option<String>,
    pub ticket: Option<String>,
    pub session: Option<String>,
    pub card: Option<String>,
    /// Files the fact is about, at most [`MAX_FILES`].
    pub files: Vec<String>,
    pub files_total: usize,
    pub added: u64,
    pub removed: u64,
}

impl Fact {
    fn new(kind: FactKind, at: OffsetDateTime, title: String) -> Self {
        Self {
            kind,
            at,
            new: true,
            title,
            detail: None,
            ticket: None,
            session: None,
            card: None,
            files: Vec::new(),
            files_total: 0,
            added: 0,
            removed: 0,
        }
    }

    fn set_files(&mut self, mut files: Vec<String>) {
        files.sort();
        files.dedup();
        self.files_total = files.len();
        files.truncate(MAX_FILES);
        self.files = files;
    }
}

/// What a theme was derived from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThemeKind {
    /// A Ticket label.
    Label,
    /// A part of the code the work touched.
    Area,
    /// A parent Ticket and its children.
    Family,
    Other,
}

impl ThemeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::Area => "area",
            Self::Family => "family",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub kind: ThemeKind,
    pub name: String,
    /// Ticket and External ticket IDs in this theme, sorted.
    pub tickets: Vec<String>,
    /// Most urgent first, then newest first.
    pub facts: Vec<Fact>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brief {
    pub since: OffsetDateTime,
    /// Nothing was marked viewed yet: `since` is [`FIRST_VIEW_DAYS`] ago.
    pub first_view: bool,
    /// The theme with the most urgent fact first.
    pub themes: Vec<Theme>,
}

impl Brief {
    pub fn count(&self, category: Category) -> usize {
        self.themes
            .iter()
            .flat_map(|t| &t.facts)
            .filter(|f| f.kind.category() == category)
            .count()
    }
}

/// One Session and what its snapshots say it changed.
#[derive(Debug, Clone)]
pub struct SessionInput {
    pub record: SessionRecord,
    pub files: Vec<FileChange>,
}

/// Everything [`compose`] looks at.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub tickets: Vec<Ticket>,
    pub sessions: Vec<SessionInput>,
    /// Cards of this Workspace.
    pub cards: Vec<Card>,
}

fn cap(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| result::cap_text(text, DETAIL_CHARS).0)
}

fn meta<'a>(card: &'a Card, key: &str) -> Option<&'a str> {
    card.meta.get(key).and_then(Value::as_str)
}

fn session_failed(s: &SessionRecord) -> bool {
    s.exit_code.is_some_and(|c| c != 0)
        || s.end_reason
            .as_deref()
            .is_some_and(|r| r == "stale" || r.starts_with("start failed"))
}

/// At `fact.detail = cards`: The agent's final message, when a result card kept it.
fn session_fact(input: &SessionInput, since: OffsetDateTime, cards: &[Card]) -> Option<Fact> {
    let s = &input.record;
    let label = s.binding.label();
    let id = short_id(&s.id);
    let ended = s.state == SessionState::Ended;
    let at = if ended {
        result::ended_at(s)
    } else {
        s.last_event_at.unwrap_or(s.started_at)
    };
    if at < since {
        return None;
    }
    let (kind, title) = if !ended {
        (
            FactKind::SessionRunning,
            format!("Session {id} is running: {label}"),
        )
    } else if session_failed(s) {
        let why = match (s.exit_code, s.end_reason.as_deref()) {
            (Some(c), _) if c != 0 => format!("exit {c}"),
            (_, reason) => reason.unwrap_or("ended").to_owned(),
        };
        (
            FactKind::SessionFailed,
            format!("Session {id} failed ({why}): {label}"),
        )
    } else {
        (
            FactKind::SessionFinished,
            format!("Session {id} finished: {label}"),
        )
    };
    let mut fact = Fact::new(kind, at, title);
    fact.session = Some(s.id.clone());
    fact.ticket = s.binding.id().map(str::to_owned);
    fact.detail = cards
        .iter()
        .find(|c| result::is_result(c) && c.session.as_ref().is_some_and(|x| x.as_str() == s.id))
        .filter(|c| c.meta.get("has_text").and_then(Value::as_bool) == Some(true))
        .and_then(|c| cap(&c.body_md));
    fact.set_files(input.files.iter().map(|f| f.path.clone()).collect());
    fact.added = input.files.iter().filter_map(|f| f.added).sum();
    fact.removed = input.files.iter().filter_map(|f| f.removed).sum();
    Some(fact)
}

impl Inputs {
    fn hide_tickets(&mut self) {
        self.tickets.clear();
        self.cards = visible_cards(std::mem::take(&mut self.cards), false);
        for s in &mut self.sessions {
            s.record.binding = Binding::Scratch;
        }
    }
}

/// At `(CardKind::Info, resolved) =>`: A dismissed Info card was seen; a result card is part of its
/// Session's fact.
fn card_fact(card: &Card, since: OffsetDateTime) -> Option<Fact> {
    let new = card.created >= since;
    let mut fact = match (card.kind, &card.resolved) {
        (CardKind::Decision, None) => {
            let mut f = Fact::new(FactKind::DecisionOpen, card.created, card.title.clone());
            f.new = new;
            f
        }
        (CardKind::Decision, Some(r)) => {
            if r.at < since {
                return None;
            }
            let label = card
                .options
                .iter()
                .find(|o| o.key == r.option_key)
                .map_or(r.option_key.as_str(), |o| o.label.as_str());
            let title = format!("{} (decided: {label})", card.title);
            Fact::new(FactKind::DecisionResolved, r.at, title)
        }
        (CardKind::Info, resolved) => {
            if !new || resolved.is_some() || result::is_result(card) {
                return None;
            }
            let failed = meta(card, "type") == Some(INFO_META)
                && matches!(
                    meta(card, "outcome"),
                    Some("invalid" | "failed" | "timeout")
                );
            let kind = if failed {
                FactKind::ReviewFailed
            } else {
                FactKind::InfoCard
            };
            Fact::new(kind, card.created, card.title.clone())
        }
    };
    fact.card = Some(card.id.clone());
    fact.ticket = card.ticket.clone();
    fact.session = card.session.as_ref().map(|s| s.as_str().to_owned());
    fact.detail = cap(&card.body_md);
    if let Some(file) = meta(card, "file") {
        fact.set_files(vec![file.replace('\\', "/")]);
    }
    Some(fact)
}

fn ticket_facts(t: &Ticket, since: OffsetDateTime, out: &mut Vec<Fact>) {
    let id = t.id.to_string();
    let mut push = |mut f: Fact| {
        f.ticket = Some(id.clone());
        out.push(f);
    };
    let closed = t.closed.filter(|at| t.state == State::Done && *at >= since);
    if let Some(at) = closed {
        let title = format!("{id} done: {}", t.title);
        let mut f = Fact::new(FactKind::TicketClosed, at, title);
        f.detail = t.close_reason.as_deref().and_then(cap);
        push(f);
    } else if t.created >= since {
        let title = format!("{id} created: {}", t.title);
        let mut f = Fact::new(FactKind::TicketCreated, t.created, title);
        let from: Vec<String> = t.discovered_from.iter().map(ToString::to_string).collect();
        if !from.is_empty() {
            f.detail = Some(format!("Discovered from {}", from.join(", ")));
        }
        push(f);
    }
    let mut new: Vec<_> = t.comments.iter().filter(|c| c.at >= since).collect();
    new.sort_by_key(|c| c.at);
    if let Some(last) = new.last() {
        let plural = if new.len() == 1 { "" } else { "s" };
        let title = format!("{id}: {} new comment{plural}", new.len());
        let mut f = Fact::new(FactKind::TicketComments, last.at, title);
        let quoted: Vec<String> = new[new.len().saturating_sub(MAX_COMMENTS)..]
            .iter()
            .map(|c| format!("{}: {}", c.author, c.text))
            .collect();
        f.detail = cap(&quoted.join("\n"));
        push(f);
    }
}

/// The first two folders of a relative path; `None` for a file at the root or outside it.
fn area(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if path.starts_with('/') || path.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    parts.pop();
    parts.truncate(2);
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The most frequent item; ties go to the alphabetically first.
fn most_common(items: impl Iterator<Item = String>) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for item in items {
        *counts.entry(item).or_default() += 1;
    }
    counts
        .into_iter()
        .min_by_key(|(name, n)| (Reverse(*n), name.clone()))
        .map(|(name, _)| name)
}

/// `kiln-12.1.3` -> `kiln-12`.
fn family_root(id: &str) -> &str {
    id.split_once('.').map_or(id, |(root, _)| root)
}

fn urgency(f: &Fact) -> (Category, Reverse<OffsetDateTime>) {
    (f.kind.category(), Reverse(f.at))
}

/// Puts each fact under a theme. All facts of one Ticket share it: its most widely shared label,
/// else the code area its facts touch most, else its parent family, else "other". A fact without
/// a Ticket goes by its own files.
///
/// At `let mut shared: HashMap<&str, usize> = …`: How many of the briefed Tickets carry each label.
///
/// At `themes.sort_by_key(|t| …`: Stable sort: equally urgent themes keep the (kind, name) order of
/// the map.
fn group(facts: Vec<Fact>, tickets: &[Ticket]) -> Vec<Theme> {
    let key = |id: &str| id.to_lowercase();
    let by_id: HashMap<String, &Ticket> = tickets
        .iter()
        .map(|t| (key(&t.id.to_string()), t))
        .collect();
    let families: BTreeSet<&str> = by_id
        .keys()
        .filter(|id| id.contains('.'))
        .map(|id| family_root(id))
        .collect();
    let mut files: HashMap<String, Vec<String>> = HashMap::new();
    for f in &facts {
        if let Some(t) = &f.ticket {
            files.entry(key(t)).or_default().extend(f.files.clone());
        }
    }
    let mut shared: HashMap<&str, usize> = HashMap::new();
    for t in files.keys().filter_map(|id| by_id.get(id)) {
        for l in &t.labels {
            *shared.entry(l.as_str()).or_default() += 1;
        }
    }
    let theme_of = |f: &Fact| -> (ThemeKind, String) {
        let id = f.ticket.as_deref().map(key);
        let label = id.as_ref().and_then(|id| by_id.get(id)).and_then(|t| {
            t.labels
                .iter()
                .min_by_key(|l| (Reverse(shared.get(l.as_str()).copied()), l.as_str()))
        });
        if let Some(label) = label {
            return (ThemeKind::Label, label.clone());
        }
        let touched = id.as_ref().and_then(|id| files.get(id)).unwrap_or(&f.files);
        if let Some(a) = most_common(touched.iter().filter_map(|p| area(p))) {
            return (ThemeKind::Area, a);
        }
        if let Some(id) = &id {
            let root = family_root(id);
            if families.contains(root) {
                let name = by_id
                    .get(root)
                    .map_or_else(|| root.to_owned(), |t| t.title.clone());
                return (ThemeKind::Family, name);
            }
        }
        (ThemeKind::Other, "other".to_owned())
    };
    let mut grouped: BTreeMap<(ThemeKind, String), Vec<Fact>> = BTreeMap::new();
    for f in &facts {
        grouped.entry(theme_of(f)).or_default().push(f.clone());
    }
    let mut themes: Vec<Theme> = grouped
        .into_iter()
        .map(|((kind, name), mut facts)| {
            facts.sort_by(|a, b| {
                urgency(a).cmp(&urgency(b)).then_with(|| {
                    (a.kind, &a.ticket, &a.session, &a.card, &a.title)
                        .cmp(&(b.kind, &b.ticket, &b.session, &b.card, &b.title))
                })
            });
            let tickets: BTreeSet<String> = facts.iter().filter_map(|f| f.ticket.clone()).collect();
            Theme {
                kind,
                name,
                tickets: tickets.into_iter().collect(),
                facts,
            }
        })
        .collect();
    themes.sort_by_key(|t| t.facts.first().map(urgency));
    themes
}

/// The brief of `inputs` since `since` (inclusive). Open decisions are included whatever their
/// age.
pub fn compose(inputs: &Inputs, since: OffsetDateTime, first_view: bool) -> Brief {
    let mut facts: Vec<Fact> = Vec::new();
    facts.extend(inputs.cards.iter().filter_map(|c| card_fact(c, since)));
    facts.extend(
        inputs
            .sessions
            .iter()
            .filter_map(|s| session_fact(s, since, &inputs.cards)),
    );
    for t in &inputs.tickets {
        ticket_facts(t, since, &mut facts);
    }
    Brief {
        since,
        first_view,
        themes: group(facts, &inputs.tickets),
    }
}

/// What a Session changed, from its start and end snapshots; empty without both.
fn session_files(index: &Index, session: &str) -> Vec<FileChange> {
    let Ok(rows) = index.snapshots(session) else {
        return Vec::new();
    };
    let pick = |kind| rows.iter().find(|r| r.kind == kind && r.is_ok());
    let (Some(start), Some(end)) = (pick(SnapKind::Start), pick(SnapKind::End)) else {
        return Vec::new();
    };
    diff::summary(Path::new(&start.common), &start.commit, &end.commit).unwrap_or_default()
}

/// Reads the Workspace of `index` (sync Tickets and Sessions first) and composes the brief since
/// `since`, else since [`FIRST_VIEW_DAYS`] before `now`. Writes nothing; marking the brief as
/// viewed is [`mark_viewed`]. A Ticket file that no longer reads is left out.
pub fn gather(
    index: &Index,
    dirs: &Dirs,
    since: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<Brief> {
    gather_with(index, dirs, since, now, true)
}

/// [`gather`], leaving out everything about Tickets when `tickets` is false (the app with
/// Tickets off): no Ticket facts or Ticket cards, and no Ticket named on a Session.
///
/// At `let recent = record.state == SessionState::Ended …`: Only Sessions that can appear are worth
/// a git call.
pub fn gather_with(
    index: &Index,
    dirs: &Dirs,
    since: Option<OffsetDateTime>,
    now: OffsetDateTime,
    tickets_shown: bool,
) -> Result<Brief> {
    let first_view = since.is_none();
    let since = since.unwrap_or_else(|| now - Duration::days(FIRST_VIEW_DAYS));
    let workspace = workspace_key_of(index.workspace());
    let tickets = index
        .list(&ListQuery::default())?
        .iter()
        .filter_map(|t| Ticket::read(&t.path).ok())
        .collect();
    let sessions = index
        .sessions()?
        .into_iter()
        .map(|record| {
            let recent = record.state == SessionState::Ended && result::ended_at(&record) >= since;
            let files = if recent {
                session_files(index, &record.id)
            } else {
                Vec::new()
            };
            SessionInput { record, files }
        })
        .collect();
    let cards = CardStore::new(dirs.cards_file())
        .load()?
        .cards
        .into_iter()
        .filter(|c| c.workspace == workspace)
        .collect();
    let mut inputs = Inputs {
        tickets,
        sessions,
        cards,
    };
    if !tickets_shown {
        inputs.hide_tickets();
    }
    Ok(compose(&inputs, since, first_view))
}
