//! The cards panel's view model (pure, no GPUI): which cards show and in what order, how a body
//! is condensed, and what a card says about itself. The card component and the 8.2 Ticker
//! render [`CardView`]s built here.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use kiln_core::cards::{
    ANSWERED_FROM, Card, CardKind, CardOption, DECISION_META, DECLINE, FileRef, Label, Mock, OTHER,
    PASSED, counts,
};
use kiln_core::decide::REPLACED;
use kiln_core::drift::short_id;
use kiln_core::github::Checks;
use kiln_core::pr_card::{self, PrFacts, Seen};
use kiln_core::proposals;

use crate::result_view::{ResultView, result_view};
use kiln_core::review::deliver::{Delivery, DeliveryStatus, Verdict};
use kiln_core::scripts::card::{self as script, Step};
use kiln_core::session::short_id as id_end;
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;

/// Info cards show this much of the body until expanded.
pub const INFO_LINES: usize = 3;
pub const INFO_CHARS: usize = 240;
/// Decision cards show their whole body up to this much.
pub const DECISION_LINES: usize = 8;
pub const DECISION_CHARS: usize = 1200;

/// A body cut for a compact card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condensed {
    /// Markdown source of the part shown (fenced code that was cut is closed again).
    pub text: String,
    /// Something was left out.
    pub truncated: bool,
}

/// The first `max_lines` non-blank lines of `body`, at most `max_chars` characters. The cut is
/// deterministic: at a line start when the line limit hits, else at the last space before the
/// character limit.
pub fn condense(body: &str, max_lines: usize, max_chars: usize) -> Condensed {
    let body = body.trim();
    let mut end = body.len();
    let mut seen = 0;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        if !line.trim().is_empty() {
            seen += 1;
            if seen > max_lines {
                end = offset;
                break;
            }
        }
        offset += line.len();
    }
    let mut cut = &body[..end];
    if cut.chars().count() > max_chars {
        let mut stop = cut
            .char_indices()
            .nth(max_chars)
            .map_or(cut.len(), |(i, _)| i);
        if let Some(space) = cut[..stop].rfind([' ', '\n'])
            && space > stop / 2
        {
            stop = space;
        }
        end = stop;
        cut = &body[..end];
    }
    if end >= body.len() {
        return Condensed {
            text: body.to_owned(),
            truncated: false,
        };
    }
    let mut text = cut.trim_end().to_owned();
    let fences = text
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .count();
    if fences % 2 == 1 {
        text.push_str("\n```");
    }
    Condensed {
        text,
        truncated: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardFilter {
    #[default]
    All,
    Decisions,
    Info,
}

impl CardFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::Decisions, Self::Info];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Decisions => "Decisions",
            Self::Info => "Info",
        }
    }

    fn admits(self, kind: CardKind) -> bool {
        match self {
            Self::All => true,
            Self::Decisions => kind == CardKind::Decision,
            Self::Info => kind == CardKind::Info,
        }
    }
}

/// What the card panel shows: the views a status bar chip can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelTarget {
    /// Sessions at a permission prompt or a question.
    NeedsYou,
    Cards(CardFilter),
    /// A live card per agent Session.
    Sessions,
    /// Tickets that wait on you.
    Tickets,
    /// What the retro read and what repeats.
    Retro,
}

impl PanelTarget {
    /// The same view, whatever its filter.
    pub fn same_view(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
}

/// What the panel remembers between renders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelState {
    pub filter: CardFilter,
    pub show_resolved: bool,
    /// Only the open Ticket's cards (offered while a Ticket is open).
    pub ticket_only: bool,
    /// Cards whose body is shown in full.
    pub expanded: BTreeSet<String>,
    /// Cards whose evidence is folded out.
    pub unfolded: BTreeSet<String>,
    /// The option chosen on a card, not sent yet.
    pub chosen: BTreeMap<String, String>,
    /// Cards answered since the panel opened: they stay listed, resolved.
    pub answered: BTreeSet<String>,
    /// The put-aside cards are folded out.
    pub show_put_aside: bool,
    /// Pull request cards whose Chat was pressed.
    pub chatting: BTreeSet<String>,
    /// The pull request card waiting for the second press of Merge, and what it showed at the
    /// first.
    pub armed: Option<(String, Seen)>,
    /// Merge's keys pressed on a card and not released since.
    pub held: BTreeSet<&'static str>,
    pub parts_open: HashMap<String, usize>,
}

impl PanelState {
    pub fn toggle_part(&mut self, card: &str, index: usize) {
        if self.parts_open.get(card) == Some(&index) {
            self.parts_open.remove(card);
        } else {
            self.parts_open.insert(card.to_owned(), index);
        }
    }

    pub fn toggle_expanded(&mut self, id: &str) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_owned());
        }
    }

    pub fn toggle_evidence(&mut self, id: &str) {
        if !self.unfolded.remove(id) {
            self.unfolded.insert(id.to_owned());
        }
    }

    /// Closes what `id` has folded out (body or evidence); false when nothing was.
    pub fn collapse(&mut self, id: &str) -> bool {
        let body = self.expanded.remove(id);
        let evidence = self.unfolded.remove(id);
        body || evidence
    }
}

/// The cards to list: open ones before those put aside before resolved ones (when shown),
/// Decisions before Infos, urgent ones first, then the oldest first. `open_ticket` is the Ticket open in the sidebar, used by `ticket_only`.
pub fn visible<'a>(
    cards: &'a [Card],
    state: &PanelState,
    open_ticket: Option<&str>,
) -> Vec<&'a Card> {
    let mut out: Vec<&Card> = cards
        .iter()
        .filter(|c| c.is_open() || state.show_resolved || state.answered.contains(&c.id))
        .filter(|c| state.filter.admits(c.kind))
        .filter(|c| match (state.ticket_only, open_ticket) {
            (true, Some(t)) => c
                .ticket
                .as_deref()
                .is_some_and(|x| x.eq_ignore_ascii_case(t)),
            _ => true,
        })
        .collect();
    let rank = |c: &Card| {
        let state = match (c.is_open(), c.put_aside) {
            (true, false) => 0,
            (true, true) => 1,
            (false, _) => 2,
        };
        (state, c.kind != CardKind::Decision, !c.urgent)
    };
    out.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.created.cmp(&b.created))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// Keeps the order of the list on screen (`held`, card IDs) while the user reads or types in it:
/// cards not in it go to the end, in their own order.
pub fn hold_order<'a>(mut cards: Vec<&'a Card>, held: &[String]) -> Vec<&'a Card> {
    cards.sort_by_key(|c| held.iter().position(|id| *id == c.id).unwrap_or(held.len()));
    cards
}

/// Whether a card waits under the "Put aside" fold.
pub fn is_put_aside(card: &Card) -> bool {
    card.is_open() && card.put_aside
}

/// Open cards by kind, as `(decisions, infos)`. Put-aside cards are not counted.
pub fn open_counts(cards: &[Card]) -> (usize, usize) {
    let open = cards.iter().filter(|c| counts(c) && !c.put_aside);
    open.fold((0, 0), |(d, i), c| match c.kind {
        CardKind::Decision => (d + 1, i),
        CardKind::Info => (d, i + 1),
    })
}

/// "just now", "5m ago", "3h ago", "2d ago".
pub fn relative_time(created: OffsetDateTime, now: OffsetDateTime) -> String {
    let secs = (now - created).whole_seconds().max(0);
    match secs {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// "Session 3": the number of the Session's terminal while it is open, else the end of its ID.
/// Empty when the card has no Session.
pub fn who_line(card: &Card, number: Option<u32>) -> String {
    let session = number.map(|n| n.to_string()).or_else(|| {
        let s = card.session.as_ref()?;
        Some(id_end(s.as_str()).to_owned())
    });
    session.map(|s| format!("Session {s}")).unwrap_or_default()
}

/// Names the Session in the header and in a title that named it by its ID the same way: the
/// number of its terminal while that is open, else the end of its ID.
pub fn with_session(mut view: CardView, card: &Card, open: Option<(u32, TerminalId)>) -> CardView {
    if let Some(s) = &card.session {
        let number = open.map(|(n, _)| n);
        view.who = who_line(card, number);
        let name = number.map_or_else(|| id_end(s.as_str()).to_owned(), |n| n.to_string());
        view.title = view.title.replace(
            &format!("Session {}", short_id(s.as_str())),
            &format!("Session {name}"),
        );
    }
    view.terminal = open;
    view
}

/// What Enter does on a focused card: a Decision's recommended option, else its first; an Info card's `dismiss` (never
/// a side effect such as `attach`), else its first option.
pub fn primary_option(card: &Card) -> Option<&CardOption> {
    match card.kind {
        CardKind::Decision => card
            .options
            .iter()
            .find(|o| o.recommended)
            .or_else(|| card.options.first()),
        CardKind::Info => card
            .options
            .iter()
            .find(|o| o.key == "dismiss")
            .or_else(|| card.options.first()),
    }
}

/// What sending a card does, as the option key and the text that goes with it. `agent` cards
/// take a note or an answer of the user's own; `from_box` is Ctrl+Enter in the text box, which
/// alone sends the text as that answer. `None` when there is nothing to send.
pub fn outgoing(
    agent: bool,
    chosen: Option<&str>,
    text: &str,
    from_box: bool,
) -> Option<(String, Option<String>)> {
    let text = Some(text.trim()).filter(|t| agent && !t.is_empty());
    match chosen {
        Some(key) => Some((key.to_owned(), text.map(str::to_owned))),
        None if from_box => text.map(|t| (OTHER.to_owned(), Some(t.to_owned()))),
        None => None,
    }
}

pub fn effective_choice(rows: &[OptionRow], stored: Option<&str>) -> Option<String> {
    stored
        .filter(|key| rows.iter().any(|r| r.key == *key))
        .map(str::to_owned)
}

pub fn stepped(rows: &[OptionRow], current: Option<&str>, by: i32) -> Option<String> {
    let at = current.and_then(|key| rows.iter().position(|r| r.key == key));
    let to = match at {
        Some(at) => at.saturating_add_signed(by as isize).min(rows.len() - 1),
        None => rows.iter().position(|r| r.recommended).unwrap_or(0),
    };
    rows.get(to).map(|r| r.key.clone())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Send,
    FromBox,
    Other,
    Decline,
}

pub fn answer_for(
    agent: bool,
    how: How,
    chosen: Option<&str>,
    text: &str,
) -> Option<(String, Option<String>)> {
    match how {
        How::Other => outgoing(agent, None, text, true),
        How::Decline if agent => Some((
            DECLINE.to_owned(),
            outgoing(agent, Some(OTHER), text, false)?.1,
        )),
        How::Decline => None,
        How::Send | How::FromBox => outgoing(agent, chosen, text, how == How::FromBox),
    }
}

/// The answer a resolved card shows: the option's label and the note, and the phone it came from.
fn answer_given(card: &Card) -> Option<String> {
    let said = answer_said(card)?;
    Some(match card.meta[ANSWERED_FROM].as_str() {
        Some(phone) => format!("{said}. Answered from {phone}"),
        None => said,
    })
}

fn answer_said(card: &Card) -> Option<String> {
    let r = card.resolved.as_ref()?;
    let note = r.text.as_deref();
    if r.option_key == PASSED {
        let why = match card.meta["passed_reason"].as_str() {
            Some("ticket_closed") => "Ticket closed",
            _ => "Session ended",
        };
        return Some(match note {
            Some(answer) => format!("Passed: {answer}. {why}"),
            None => format!("Passed. {why}"),
        });
    }
    if pr_card::is_pr(card) {
        return Some(match note {
            Some(pr_card::MERGED) => "Merged".to_owned(),
            Some(pr_card::CLOSED) => "Closed".to_owned(),
            _ => r.option_key.clone(),
        });
    }
    let label = match r.option_key.as_str() {
        OTHER => return Some(format!("Something else: {}", note.unwrap_or_default())),
        DECLINE => "Declined".to_owned(),
        key => card
            .options
            .iter()
            .find(|o| o.key == key)
            .filter(|_| card.kind == CardKind::Decision && !script::is_script(card))
            .map_or_else(|| key.to_owned(), |o| o.label.clone()),
    };
    Some(match note {
        Some(note) => format!("{label}. Note: {note}"),
        None => label,
    })
}

/// The least width of one of the two pictures of a pull request card.
pub const PICTURE_MIN: f32 = 160.0;

/// The width of each of Before and After in `available`: half while both fit side by side, else
/// all of it, which puts Before above After. A grown picture has all of it too.
pub fn picture_width(available: f32, gap: f32, grown: bool) -> f32 {
    let half = (available - gap) / 2.0;
    if grown || half < PICTURE_MIN {
        available
    } else {
        half
    }
}

/// What an open pull request card shows besides its title and sentence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrLines {
    /// Checks, repository, number, base branch and lines.
    pub facts: String,
    /// The head commit and base branch on screen.
    pub seen: Seen,
    /// Why Merge is off.
    pub blocked: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Why the last button did not finish.
    pub note: Option<String>,
    /// Why GitHub could not be asked for the checks.
    pub trouble: Option<String>,
    /// A button's call to GitHub is running.
    pub busy: bool,
    /// Merge was pressed once by key.
    pub armed: bool,
}

/// The checks of a pull request, in words.
pub fn checks_line(c: Checks) -> String {
    let total = c.passed + c.failed + c.pending;
    let noun = if total == 1 { "check" } else { "checks" };
    if total == 0 {
        return "No checks".to_owned();
    }
    if c.passed == total {
        return format!("{total} {noun} passed");
    }
    [
        (c.failed, "failed"),
        (c.pending, "running"),
        (c.passed, "passed"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect::<Vec<_>>()
    .join(", ")
}

fn pr_lines(f: &PrFacts) -> PrLines {
    let files = if f.files == 1 { "file" } else { "files" };
    PrLines {
        facts: format!(
            "{} \u{b7} {} #{} \u{b7} into {} \u{b7} +{} \u{2212}{} in {} {files}",
            checks_line(f.checks),
            f.repo,
            f.number,
            f.base,
            f.added,
            f.removed,
            f.files,
        ),
        seen: f.seen(),
        blocked: f.merge_blocked(),
        before: f.before.clone(),
        after: f.after.clone(),
        note: f.note.clone(),
        ..PrLines::default()
    }
}

/// The line saying what the chosen button does: the one pointed at, else Merge.
pub fn pr_says(pr: &PrLines, options: &[CardOption], pointed: Option<&str>) -> Option<String> {
    if pr.busy {
        return Some("Waiting for GitHub\u{2026}".to_owned());
    }
    if pr.armed {
        return Some("Press M or Enter again to merge.".to_owned());
    }
    let key = pointed.unwrap_or(pr_card::MERGE);
    if key == pr_card::MERGE && pr.blocked.is_some() {
        return None;
    }
    options
        .iter()
        .find(|o| o.key == key)
        .and_then(|o| o.effect.clone())
}

/// The open card that replaced `old` (`kiln decide --replaces`): of the same Session, keeping
/// its creation time.
pub fn successor<'a>(old: &Card, cards: &'a [Card]) -> Option<&'a Card> {
    let replaced = old
        .resolved
        .as_ref()
        .is_some_and(|r| r.option_key == REPLACED);
    let millis = |c: &Card| c.created.unix_timestamp_nanos() / 1_000_000;
    cards.iter().filter(|_| replaced).find(|c| {
        c.is_open() && c.id != old.id && c.session == old.session && millis(c) == millis(old)
    })
}

/// Everything a card component draws.
#[derive(Debug, Clone, PartialEq)]
pub struct CardView {
    pub id: String,
    pub kind: CardKind,
    /// The tag before the title.
    pub label: Label,
    /// Chat was pressed: the card is marked "In conversation".
    pub chatting: bool,
    /// An open pull request card.
    pub pr: Option<PrLines>,
    pub title: String,
    /// Session and Ticket, at the top left (see [`who_line`]).
    pub who: String,
    pub ticket: Option<String>,
    /// The age, at the top right.
    pub age: String,
    pub urgent: bool,
    /// The one-sentence answer under the title.
    pub answer: Option<String>,
    /// The options of an open Decision card, compared in rows.
    pub rows: Vec<OptionRow>,
    /// An agent raised it (ADR-0014): it takes a note, something else and decline.
    pub agent: bool,
    /// The row chosen and not yet sent.
    pub chosen: Option<String>,
    /// The text box holds something.
    pub noted: bool,
    pub put_aside: bool,
    /// What backs the card up, folded until asked for.
    pub evidence: Option<EvidenceView>,
    /// The evidence is folded out.
    pub unfolded: bool,
    /// The facts line of a result card (duration, files changed, exit status).
    pub facts: Option<String>,
    pub body: Condensed,
    /// The body can be shown in full or condensed again.
    pub expandable: bool,
    pub expanded: bool,
    /// Buttons to show (none once resolved).
    pub options: Vec<CardOption>,
    /// What Enter picks (see [`primary_option`]); `None` once resolved.
    pub primary: Option<String>,
    /// The option that resolved the card.
    pub resolved: Option<String>,
    /// "Open" has somewhere to go.
    pub can_open: bool,
    /// A result card whose Session has a live card: it gets "Show Session".
    pub show_session: bool,
    /// The Session that raised the card.
    pub session: Option<String>,
    /// Where an accepted review finding is on its way to the agent.
    pub delivery: Option<DeliveryView>,
    /// The command an open Script card asks to save, shown whole.
    pub script: Option<ScriptView>,
    /// The number and terminal of the card's Session, while its terminal is open.
    pub terminal: Option<(u32, TerminalId)>,
    /// The draft of a Skill, hook or proposed Script, and what a saved one can take back.
    pub proposal: Option<ProposalView>,
    pub result: Option<ResultView>,
    pub part_open: Option<usize>,
    pub wide: bool,
    pub grown: Option<usize>,
}

/// One block of a draft as its box shows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Part {
    /// Kiln's words: what follows and where it goes.
    Note(String),
    /// The text as it is written.
    Text(String),
    /// A hook's command: it runs by itself, so it stands apart.
    Command(String),
}

/// What saving a proposal would write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    /// The user's new name, when one was typed.
    pub name: Option<String>,
    pub parts: Vec<Part>,
    /// The option keys that can save exactly this.
    pub save: Vec<String>,
    /// A name is taken: the card asks for another.
    pub rename: bool,
    pub fingerprint: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProposalView {
    pub open: bool,
    /// How often it was seen, then a line per Session.
    pub sightings: Vec<String>,
    pub preview: Option<Preview>,
    /// The end of this preview was on screen.
    pub seen: bool,
    /// A save or an undo is running.
    pub busy: bool,
    /// The files a saved card wrote.
    pub saved: Vec<String>,
    pub undo: bool,
    pub undone: bool,
}

impl ProposalView {
    /// Whether option `key` can save now.
    pub fn allows(&self, key: &str) -> bool {
        let shown = self.preview.as_ref();
        self.seen && !self.busy && shown.is_some_and(|p| p.save.iter().any(|k| k == key))
    }
}

/// Whether option `key` writes what the card proposes.
pub fn is_save(key: &str) -> bool {
    key == script::SAVE || proposals::Destination::from_option(key).is_some()
}

/// "Seen N times" and why, a line per Session. `number` is that of a Session's open terminal.
pub fn sightings(card: &Card, number: impl Fn(&str) -> Option<u32>) -> Vec<String> {
    let seen = card.meta["evidence"].as_array();
    let Some(seen) = seen.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let count = match seen.len() {
        1 => "Seen once".to_owned(),
        n => format!("Seen {n} times"),
    };
    let lines = seen.iter().map(|one| {
        let session = one["session"].as_str().unwrap_or_default();
        let name = number(session).map_or_else(|| short_id(session).to_owned(), |n| n.to_string());
        let why = one["why"].as_str().unwrap_or_default();
        format!("Session {name}: {why}")
    });
    std::iter::once(count).chain(lines).collect()
}

/// Puts what was read of the draft on a proposal card, and on an open one the save buttons,
/// which stay off until [`ProposalView::allows`] them. [`card_view`] leaves them out.
pub fn with_proposal(mut view: CardView, card: &Card, read: ProposalView) -> CardView {
    let Some(of_card) = view.proposal.take() else {
        return view;
    };
    if card.is_open() {
        view.options = card.options.clone();
    }
    view.proposal = Some(ProposalView {
        sightings: read.sightings,
        preview: read.preview,
        seen: read.seen,
        busy: read.busy,
        ..of_card
    });
    view
}

/// What [`card_view`] knows of a proposal from the card alone.
fn proposal_of(card: &Card) -> Option<ProposalView> {
    let saved = card.meta["saved"].is_object();
    if !(card.is_open() && proposals::is_proposed(card)) && !saved {
        return None;
    }
    let undone = card.meta["undone"] == true;
    let files = (saved && !undone).then(|| proposals::saved_files(card));
    Some(ProposalView {
        open: card.is_open(),
        saved: files
            .unwrap_or_default()
            .iter()
            .map(|p| p.display().to_string())
            .collect(),
        undo: saved && !undone && !card.is_open(),
        undone,
        ..ProposalView::default()
    })
}

/// One option of a Decision card: its mark, label and what it gives up, gets and does. A card
/// written before these fields existed has the label alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionRow {
    pub key: String,
    pub label: String,
    pub gives: Option<String>,
    pub gets: Option<String>,
    pub effect: Option<String>,
    pub recommended: bool,
}

impl OptionRow {
    pub fn tag(&self) -> Option<&'static str> {
        self.recommended.then_some("default")
    }
}

impl From<&CardOption> for OptionRow {
    fn from(o: &CardOption) -> Self {
        Self {
            key: o.key.clone(),
            label: o.label.clone(),
            gives: o.gives.clone(),
            gets: o.gets.clone(),
            effect: o.effect.clone(),
            recommended: o.recommended,
        }
    }
}

/// The folded part of a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceView {
    /// Markdown: the body of a card that leads with an answer.
    pub detail: String,
    pub files: Vec<FileRef>,
    pub diff: bool,
    pub image: Option<String>,
    pub mock: Option<Mock>,
}

impl EvidenceView {
    /// What the fold holds, as its button says it.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.detail.is_empty() {
            parts.push("details".to_owned());
        }
        match self.files.len() {
            0 => {}
            1 => parts.push("1 file".to_owned()),
            n => parts.push(format!("{n} files")),
        }
        if self.diff {
            parts.push("diff".to_owned());
        }
        if self.image.is_some() {
            parts.push("image".to_owned());
        }
        if self.mock.is_some() {
            parts.push("mock-up".to_owned());
        }
        format!("Evidence: {}", parts.join(", "))
    }
}

/// An open Script card's text on its way to the screen (11.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptView {
    Loading,
    Ready(Vec<Step>),
    /// It cannot be shown as it was, so it cannot be saved.
    Unavailable(String),
}

/// Offers `save` on an open Script card once its whole text is there to draw. [`card_view`]
/// leaves it out, so a place that does not show the text cannot approve it.
pub fn with_script(
    mut view: CardView,
    card: &Card,
    loaded: Option<&Result<Vec<Step>, String>>,
) -> CardView {
    if view.script.is_none() {
        return view;
    }
    match loaded {
        Some(Ok(steps)) => {
            view.script = Some(ScriptView::Ready(steps.clone()));
            view.options = card.options.clone();
        }
        Some(Err(e)) => view.script = Some(ScriptView::Unavailable(e.clone())),
        None => {}
    }
    view
}

/// An accepted finding's delivery as the card shows it (9.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryView {
    pub sent: bool,
    pub label: String,
    /// "Send now" is offered: pending, and the only thing in the way is that the agent is busy.
    pub can_send_now: bool,
    /// The send button's text: "Send now", or "Send after my text" when the user has a draft.
    pub send_label: &'static str,
    /// "Cancel send" is offered: pending.
    pub can_cancel: bool,
}

/// The view of a delivery; `verdict` is the pump's latest answer for a pending one.
pub fn delivery_view(d: &Delivery, verdict: Option<Verdict>) -> DeliveryView {
    match &d.status {
        DeliveryStatus::Delivered { .. } => DeliveryView {
            sent: true,
            label: "Sent to the agent".into(),
            can_send_now: false,
            send_label: "Send now",
            can_cancel: false,
        },
        DeliveryStatus::Cancelled { .. } => DeliveryView {
            sent: false,
            label: "Not sent (cancelled)".into(),
            can_send_now: false,
            send_label: "Send now",
            can_cancel: false,
        },
        DeliveryStatus::Pending => DeliveryView {
            sent: false,
            label: match verdict {
                Some(v) => format!("Not sent yet: {}", v.label()),
                None => "Not sent yet: queued".into(),
            },
            can_send_now: verdict.is_some_and(Verdict::forceable),
            send_label: verdict.map_or("Send now", Verdict::send_now_label),
            can_cancel: true,
        },
    }
}

/// The view of `card`. Info cards condense to [`INFO_LINES`] lines, Decision cards to
/// [`DECISION_LINES`]; an expanded card shows its whole body. A card with an answer keeps its
/// body in the evidence fold; an older one draws it where the answer would be.
///
/// At `let folded = card.kind == CardKind::Decision && …`: A resolved Decision folds to its
/// question and the answer given.
///
/// At `primary: primary_option(card)`: No Enter shortcut on a Script card: saving takes a
/// deliberate click.
pub fn card_view(card: &Card, expanded: bool, now: OffsetDateTime) -> CardView {
    let (lines, chars) = match card.kind {
        CardKind::Info => (INFO_LINES, INFO_CHARS),
        CardKind::Decision => (DECISION_LINES, DECISION_CHARS),
    };
    let proposed = card.is_open() && proposals::is_proposed(card);
    let (lines, chars) = if proposed {
        (usize::MAX, usize::MAX)
    } else {
        (lines, chars)
    };
    let leads = card.kind == CardKind::Decision && card.answer.is_some();
    let shown_body = if leads { "" } else { card.body_md.as_str() };
    let short = condense(shown_body, lines, chars);
    let expandable = short.truncated;
    let show_full = expanded && expandable;
    let body = if show_full {
        Condensed {
            text: card.body_md.trim().to_owned(),
            truncated: false,
        }
    } else {
        short
    };
    let is_script = card.is_open() && script::is_script(card);
    // Saving waits for a view that shows the draft: for a Script its steps, for a Skill or a hook
    // none yet.
    let unseen_save = |o: &&CardOption| {
        (is_script && o.key == script::SAVE)
            || (proposals::is_proposal(card)
                && proposals::Destination::from_option(&o.key).is_some())
    };
    let pr = PrFacts::of(card)
        .filter(|_| card.is_open())
        .map(|f| pr_lines(&f));
    let rows = if card.kind == CardKind::Decision
        && card.is_open()
        && !script::is_script(card)
        && !proposed
        && pr.is_none()
    {
        card.options
            .iter()
            .filter(|o| !unseen_save(o))
            .map(OptionRow::from)
            .collect()
    } else {
        Vec::new()
    };
    let folded = card.kind == CardKind::Decision && !card.is_open() && !script::is_script(card);
    let body = if folded {
        Condensed {
            text: String::new(),
            truncated: false,
        }
    } else {
        body
    };
    let detail = if leads { card.body_md.trim() } else { "" };
    let backed = !folded && (!detail.is_empty() || !card.evidence.is_empty());
    let evidence = backed.then(|| EvidenceView {
        detail: detail.to_owned(),
        files: card.evidence.files.clone(),
        diff: card.evidence.diff,
        image: card.evidence.image.clone(),
        mock: card.evidence.mock.clone(),
    });
    CardView {
        terminal: None,
        id: card.id.clone(),
        kind: card.kind,
        label: card.label(),
        chatting: false,
        title: card.title.clone(),
        who: who_line(card, None),
        ticket: card.ticket.clone(),
        age: relative_time(card.created, now),
        urgent: card.urgent && card.is_open(),
        answer: card.answer.clone().filter(|_| !folded),
        rows,
        agent: card.meta["type"] == DECISION_META,
        chosen: None,
        noted: false,
        put_aside: is_put_aside(card),
        evidence,
        unfolded: false,
        facts: card
            .meta
            .get("facts")
            .and_then(|f| f.as_str())
            .filter(|_| !folded)
            .map(str::to_owned),
        body,
        expandable: expandable && !folded && card.result.is_none(),
        expanded: show_full,
        result: card.result.is_some().then(|| result_view(card, now)),
        part_open: None,
        wide: false,
        grown: None,
        options: if card.is_open() {
            card.options
                .iter()
                .filter(|o| !unseen_save(o))
                .cloned()
                .collect()
        } else {
            Vec::new()
        },
        primary: primary_option(card)
            .filter(|_| card.is_open() && !is_script && !proposed && pr.is_none())
            .map(|o| o.key.clone()),
        resolved: answer_given(card),
        can_open: card.session.is_some() || card.ticket.is_some(),
        show_session: false,
        session: card.session.as_ref().map(|s| s.as_str().to_owned()),
        delivery: None,
        script: (is_script && !proposed).then_some(ScriptView::Loading),
        proposal: proposal_of(card),
        pr,
    }
}

pub fn shows_session(view: &CardView, listed: &HashSet<String>) -> bool {
    (view.facts.is_some() || view.result.is_some())
        && view.session.as_ref().is_some_and(|s| listed.contains(s))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use kiln_core::cards::Resolution;
    use kiln_core::review::deliver::{Block, Wait};
    use kiln_core::session::SessionId;

    fn at(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + secs).unwrap()
    }

    fn card(kind: CardKind, id: &str, secs: i64, ticket: Option<&str>) -> Card {
        let mut c = Card::new(kind, format!("card {id}"), "/w");
        c.id = id.into();
        c.created = at(secs);
        c.ticket = ticket.map(str::to_owned);
        c
    }

    #[test]
    fn a_result_card_shows_its_session_however_it_was_raised() {
        let session = SessionId::generate();
        let listed = HashSet::from([session.as_str().to_owned()]);
        let mut c = card(CardKind::Info, "r", 0, None);
        c.session = Some(session);
        let plain = card_view(&c, false, at(1));
        assert!(!shows_session(&plain, &listed));
        c.result = Some(Default::default());
        for ticket in [None, Some("KLN-1".to_owned())] {
            c.ticket = ticket;
            let handed_in = card_view(&c, false, at(1));
            assert!(shows_session(&handed_in, &listed));
            assert!(!shows_session(&handed_in, &HashSet::new()));
        }
    }

    #[test]
    fn one_part_is_unfolded_at_a_time() {
        let mut state = PanelState::default();
        state.toggle_part("c", 0);
        assert_eq!(state.parts_open.get("c"), Some(&0));
        state.toggle_part("c", 1);
        assert_eq!(state.parts_open.get("c"), Some(&1));
        state.toggle_part("c", 1);
        assert_eq!(state.parts_open.get("c"), None);
    }

    #[test]
    fn a_card_answered_from_a_phone_says_so() {
        let mut c = card(CardKind::Decision, "p", 0, None);
        c.resolved = Some(Resolution {
            option_key: DECLINE.into(),
            text: None,
            at: at(1),
        });
        assert_eq!(answer_given(&c).as_deref(), Some("Declined"));
        kiln_core::cards::set_answered_from(&mut c, "Pixel");
        assert_eq!(
            answer_given(&c).as_deref(),
            Some("Declined. Answered from Pixel")
        );
    }

    #[test]
    fn the_save_buttons_are_on_only_once_the_end_was_shown() {
        let mut c = card(CardKind::Decision, "p", 0, None);
        c.meta = serde_json::json!({"type": proposals::META_TYPE, "evidence": [
            {"session": "0000aaaaaaaa00000001", "why": "Saves a search."},
        ]});
        c.options = [proposals::SAVE_PROJECT, proposals::DISMISS]
            .map(|k| CardOption {
                key: k.into(),
                label: k.into(),
                ..Default::default()
            })
            .to_vec();
        assert_eq!(
            sightings(&c, |_| Some(3)),
            ["Seen once", "Session 3: Saves a search."]
        );
        let preview = Preview {
            save: vec![proposals::SAVE_PROJECT.into()],
            fingerprint: 7,
            ..Preview::default()
        };
        let shown = |seen, busy| {
            let read = ProposalView {
                preview: Some(preview.clone()),
                seen,
                busy,
                ..ProposalView::default()
            };
            with_proposal(card_view(&c, false, at(0)), &c, read)
        };
        let allows = |v: &CardView| {
            let p = v.proposal.as_ref().unwrap();
            p.allows(proposals::SAVE_PROJECT)
        };
        assert!(!allows(&shown(false, false)));
        assert!(allows(&shown(true, false)));
        assert!(!allows(&shown(true, true)));
        let v = shown(true, false);
        assert!(v.rows.is_empty() && v.primary.is_none());
        assert_eq!(v.options.len(), 2);
        assert!(!v.proposal.unwrap().allows(proposals::SAVE_ALL));
    }

    #[test]
    fn a_script_is_offered_for_saving_only_with_its_whole_text() {
        let mut c = card(CardKind::Decision, "s", 0, None);
        c.meta = serde_json::json!({"type": script::META_TYPE});
        c.options = [script::SAVE, script::DISMISS]
            .map(|k| CardOption {
                key: k.into(),
                label: k.into(),
                ..Default::default()
            })
            .to_vec();
        let keys = |v: &CardView| v.options.iter().map(|o| o.key.clone()).collect::<Vec<_>>();
        let bare = card_view(&c, false, at(0));
        assert_eq!(keys(&bare), ["dismiss"]);
        assert_eq!(bare.primary, None);
        let failed = with_script(bare.clone(), &c, Some(&Err("changed".into())));
        assert_eq!(keys(&failed), ["dismiss"]);
        let steps = vec![Step {
            tool: "Bash".into(),
            text: "x\n".repeat(500),
        }];
        let ready = with_script(bare, &c, Some(&Ok(steps.clone())));
        assert_eq!(keys(&ready), ["save", "dismiss"]);
        assert_eq!(ready.script, Some(ScriptView::Ready(steps)));
    }

    #[test]
    fn a_proposal_offers_no_save_while_its_draft_is_not_shown() {
        let mut c = card(CardKind::Decision, "p", 0, None);
        c.meta = serde_json::json!({"type": proposals::META_TYPE});
        c.options = [
            proposals::SAVE_PROJECT,
            proposals::SAVE_ALL,
            proposals::DISMISS,
        ]
        .map(|k| CardOption {
            key: k.into(),
            label: k.into(),
            ..Default::default()
        })
        .to_vec();
        let view = card_view(&c, false, at(0));
        assert_eq!(view.options.len(), 1);
        assert_eq!(view.options[0].key, proposals::DISMISS);
        assert!(view.rows.is_empty());
        assert_eq!(view.primary, None);
    }

    #[test]
    fn condense_keeps_the_first_lines_and_marks_the_cut() {
        let body = "one\ntwo\n\nthree\nfour\nfive";
        let c = condense(body, 3, 240);
        assert_eq!(c.text, "one\ntwo\n\nthree");
        assert!(c.truncated);
        let all = condense(body, 5, 240);
        assert_eq!(all.text, body);
        assert!(!all.truncated);
        assert_eq!(
            condense("", 3, 240),
            Condensed {
                text: String::new(),
                truncated: false
            }
        );
    }

    #[test]
    fn condense_cuts_long_lines_at_a_space_and_never_inside_a_character() {
        let long = format!("{} tail", "word ".repeat(100));
        let c = condense(&long, 3, 50);
        assert!(c.truncated);
        assert!(c.text.chars().count() <= 50);
        assert!(c.text.ends_with("word"), "{:?}", c.text);
        let wide = "\u{e9}".repeat(300);
        let c = condense(&wide, 3, 240);
        assert_eq!(c.text.chars().count(), 240);
        assert!(c.truncated);
    }

    #[test]
    fn condense_closes_a_fence_it_cut_open() {
        let body = "intro\n```rust\nfn a() {}\nfn b() {}\n```\nafter";
        let c = condense(body, 3, 240);
        assert_eq!(c.text, "intro\n```rust\nfn a() {}\n```");
        assert!(c.truncated);
    }

    #[test]
    fn info_cards_condense_decisions_show_more_and_expanding_shows_all() {
        let body = (1..=12)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut info = card(CardKind::Info, "i", 0, None);
        info.body_md = body.clone();
        let v = card_view(&info, false, at(0));
        assert_eq!(v.body.text, "line 1\nline 2\nline 3");
        assert!(v.expandable && !v.expanded);
        let v = card_view(&info, true, at(0));
        assert_eq!(v.body.text, body);
        assert!(v.expanded);

        let mut decision = card(CardKind::Decision, "d", 0, None);
        decision.body_md = body.clone();
        let v = card_view(&decision, false, at(0));
        assert_eq!(v.body.text.lines().count(), DECISION_LINES);
        decision.body_md = "short".into();
        let v = card_view(&decision, true, at(0));
        assert!(!v.expandable && !v.expanded, "nothing to expand");
        assert_eq!(v.body.text, "short");
    }

    #[test]
    fn order_is_open_before_resolved_decisions_before_info_oldest_first() {
        let mut old_decision = card(CardKind::Decision, "d1", 10, None);
        old_decision.options = vec![CardOption {
            key: "a".into(),
            label: "A".into(),
            ..Default::default()
        }];
        let new_decision = card(CardKind::Decision, "d2", 30, None);
        let old_info = card(CardKind::Info, "i1", 20, None);
        let new_info = card(CardKind::Info, "i2", 40, None);
        let mut done = card(CardKind::Decision, "d3", 50, None);
        done.resolved = Some(Resolution {
            option_key: "a".into(),
            at: at(60),
            text: None,
        });
        let cards = vec![old_info, done, new_decision, new_info, old_decision];
        let ids = |s: &PanelState| -> Vec<String> {
            visible(&cards, s, None)
                .iter()
                .map(|c| c.id.clone())
                .collect()
        };
        let mut state = PanelState::default();
        assert_eq!(ids(&state), ["d1", "d2", "i1", "i2"], "resolved hidden");
        state.show_resolved = true;
        assert_eq!(ids(&state), ["d1", "d2", "i1", "i2", "d3"]);
        state.filter = CardFilter::Info;
        assert_eq!(ids(&state), ["i1", "i2"]);
        state.filter = CardFilter::Decisions;
        assert_eq!(ids(&state), ["d1", "d2", "d3"]);
    }

    #[test]
    fn the_ticket_filter_applies_only_while_a_ticket_is_open() {
        let cards = vec![
            card(CardKind::Info, "a", 1, Some("kiln-1")),
            card(CardKind::Info, "b", 2, Some("kiln-2")),
            card(CardKind::Decision, "c", 3, None),
        ];
        let mut state = PanelState {
            ticket_only: true,
            ..PanelState::default()
        };
        let ids = |t: Option<&str>, s: &PanelState| -> Vec<String> {
            visible(&cards, s, t).iter().map(|c| c.id.clone()).collect()
        };
        assert_eq!(ids(Some("KILN-2"), &state), ["b"]);
        assert_eq!(
            ids(None, &state),
            ["c", "a", "b"],
            "no open Ticket, no filter"
        );
        state.ticket_only = false;
        assert_eq!(ids(Some("kiln-2"), &state), ["c", "a", "b"]);
        assert_eq!(open_counts(&cards), (1, 2));
    }

    #[test]
    fn an_unfinished_tree_card_is_not_counted() {
        use kiln_core::result_record::{ResultRecord, TreeState};

        let mut c = card(CardKind::Info, "t", 0, Some("ux-1"));
        c.result = Some(ResultRecord {
            tree: Some(TreeState {
                total: 4,
                finished: 1,
                ..TreeState::default()
            }),
            ..ResultRecord::default()
        });
        assert_eq!(open_counts(std::slice::from_ref(&c)), (0, 0));
        if let Some(tree) = c.result.as_mut().and_then(|r| r.tree.as_mut()) {
            tree.ended = true;
        }
        assert_eq!(open_counts(std::slice::from_ref(&c)), (0, 1));
    }

    #[test]
    fn the_header_names_the_session_and_ticket_and_the_age_stands_apart() {
        let mut c = card(CardKind::Decision, "x", 0, Some("kiln-3"));
        c.session = Some(SessionId::parse("0000aaaaaaaa00000001").unwrap());
        c.title = "Is Session 0000aaaaaaaa now working on kiln-2?".into();
        let v = card_view(&c, false, at(5 * 60 + 3));
        assert_eq!(v.who, "Session 000001");
        assert_eq!(v.ticket.as_deref(), Some("kiln-3"));
        assert_eq!(v.age, "5m ago");
        let ended = with_session(v.clone(), &c, None);
        assert_eq!(ended.who, "Session 000001");
        assert_eq!(ended.title, "Is Session 000001 now working on kiln-2?");
        let v = with_session(v, &c, Some((3, TerminalId(7))));
        assert_eq!(v.who, "Session 3");
        assert_eq!(v.title, "Is Session 3 now working on kiln-2?");
        c.ticket = None;
        c.session = None;
        assert_eq!(who_line(&c, None), "");
        assert_eq!(relative_time(at(0), at(10)), "just now");
        assert_eq!(relative_time(at(0), at(3 * 3600)), "3h ago");
        assert_eq!(relative_time(at(0), at(2 * 86_400)), "2d ago");
        assert_eq!(
            relative_time(at(50), at(0)),
            "just now",
            "a clock skew never goes negative"
        );
    }

    #[test]
    fn put_aside_waits_after_open_and_urgent_leads_its_group() {
        let mut aside = card(CardKind::Decision, "aside", 0, None);
        aside.put_aside = true;
        let plain = card(CardKind::Decision, "plain", 10, None);
        let mut urgent = card(CardKind::Decision, "urgent", 20, None);
        urgent.urgent = true;
        let info = card(CardKind::Info, "info", 0, None);
        let cards = vec![aside, info, plain, urgent];
        let ids: Vec<&str> = visible(&cards, &PanelState::default(), None)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(ids, ["urgent", "plain", "info", "aside"]);
    }

    #[test]
    fn a_held_order_stays_and_new_cards_go_to_the_end() {
        let old = card(CardKind::Decision, "old", 0, None);
        let next = card(CardKind::Decision, "next", 10, None);
        let mut new = card(CardKind::Decision, "new", 20, None);
        new.urgent = true;
        let newer = card(CardKind::Info, "newer", 30, None);
        let cards = vec![old, next, new, newer];
        let held = ["next".to_owned(), "gone".to_owned(), "old".to_owned()];
        let ids: Vec<&str> = hold_order(visible(&cards, &PanelState::default(), None), &held)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(ids, ["next", "old", "new", "newer"]);
    }

    #[test]
    fn an_agent_card_leads_with_its_answer_and_compares_its_options() {
        let mut c = card(CardKind::Decision, "a", 0, None);
        c.answer = Some("Keep the old parser.".into());
        c.options = vec![CardOption {
            key: "1".into(),
            label: "Keep".into(),
            gives: Some("speed".into()),
            gets: Some("no risk".into()),
            effect: Some("Leaves it.".into()),
            recommended: true,
        }];
        let v = card_view(&c, false, at(0));
        assert_eq!(v.answer.as_deref(), Some("Keep the old parser."));
        assert_eq!(v.rows, [OptionRow::from(&c.options[0])]);
        assert_eq!(v.evidence, None);
        assert!(v.body.text.is_empty());
        c.body_md = "Detail".into();
        c.evidence.files = vec![FileRef {
            path: "/r/a.rs".into(),
            line: Some(3),
        }];
        c.evidence.diff = true;
        let v = card_view(&c, false, at(0));
        assert!(v.body.text.is_empty(), "the detail is folded");
        let e = v.evidence.unwrap();
        assert_eq!(e.detail, "Detail");
        assert_eq!(e.summary(), "Evidence: details, 1 file, diff");
    }

    #[test]
    fn an_old_card_draws_its_body_and_labelled_rows() {
        let mut c = card(CardKind::Decision, "old", 0, None);
        c.body_md = "The latest prompt mentions **kiln-2**.".into();
        c.options = vec![CardOption {
            key: "rebind".into(),
            label: "Switch".into(),
            ..Default::default()
        }];
        let v = card_view(&c, false, at(0));
        assert_eq!(v.body.text, c.body_md);
        assert_eq!((v.answer, v.evidence), (None, None));
        assert_eq!(v.rows.len(), 1);
        assert!(v.rows[0].gets.is_none() && !v.rows[0].recommended);
        c.kind = CardKind::Info;
        assert!(card_view(&c, false, at(0)).rows.is_empty());
    }

    #[test]
    fn enter_picks_the_first_decision_option_but_never_attaches() {
        let opt = |k: &str| CardOption {
            key: k.into(),
            label: k.into(),
            ..Default::default()
        };
        let mut d = card(CardKind::Decision, "d", 0, None);
        d.options = vec![opt("rebind"), opt("keep")];
        assert_eq!(primary_option(&d).unwrap().key, "rebind");
        d.options[1].recommended = true;
        assert_eq!(primary_option(&d).unwrap().key, "keep", "recommended");
        let mut i = card(CardKind::Info, "i", 0, None);
        i.options = vec![opt("attach"), opt("dismiss")];
        assert_eq!(primary_option(&i).unwrap().key, "dismiss");
        i.options = vec![opt("attach")];
        assert_eq!(primary_option(&i).unwrap().key, "attach");
        i.options.clear();
        assert!(primary_option(&i).is_none());
    }

    #[test]
    fn a_resolved_card_shows_its_choice_and_no_buttons() {
        let mut c = card(CardKind::Decision, "d", 0, Some("kiln-1"));
        c.options = vec![CardOption {
            key: "keep".into(),
            label: "Keep".into(),
            ..Default::default()
        }];
        let v = card_view(&c, false, at(0));
        assert_eq!(v.options.len(), 1);
        assert_eq!(v.primary.as_deref(), Some("keep"));
        assert!(v.can_open);
        c.resolved = Some(Resolution {
            option_key: "keep".into(),
            at: at(5),
            text: None,
        });
        let v = card_view(&c, false, at(0));
        assert!(v.options.is_empty());
        assert_eq!(v.primary, None);
        assert_eq!(v.resolved.as_deref(), Some("Keep"), "the label");
    }

    #[test]
    fn a_delivery_view_says_what_is_in_the_way_and_what_the_user_may_do() {
        let at = at(0);
        let mut d = Delivery {
            id: "c1".into(),
            queued: at,
            workspace: "/w".into(),
            session: None,
            ticket: None,
            title: String::new(),
            text: String::new(),
            answer: false,
            status: DeliveryStatus::Pending,
        };
        let v = delivery_view(&d, None);
        assert_eq!(v.label, "Not sent yet: queued");
        assert!(v.can_cancel && !v.can_send_now);
        let busy = delivery_view(&d, Some(Verdict::Wait(Wait::MidTurn)));
        assert!(busy.label.contains("working") && busy.can_send_now && busy.can_cancel);
        let draft = delivery_view(&d, Some(Verdict::Wait(Wait::Draft)));
        assert!(draft.can_send_now && draft.send_label == "Send after my text");
        assert!(!delivery_view(&d, Some(Verdict::Wait(Wait::ToolOpen))).can_send_now);
        for v in [
            Verdict::Wait(Wait::Permission),
            Verdict::Wait(Wait::Question),
            Verdict::Blocked(Block::Ended),
            Verdict::Blocked(Block::NotAgent),
        ] {
            let view = delivery_view(&d, Some(v));
            assert!(!view.can_send_now && view.can_cancel && !view.sent, "{v:?}");
        }
        d.status = DeliveryStatus::Delivered {
            at,
            terminal: Some(1),
        };
        let done = delivery_view(&d, None);
        assert!(done.sent && !done.can_cancel && done.label == "Sent to the agent");
        d.status = DeliveryStatus::Cancelled { at };
        assert!(!delivery_view(&d, None).sent);
    }

    #[test]
    fn sending_takes_the_chosen_row_or_the_typed_answer() {
        let send = |agent, chosen, text, from_box| outgoing(agent, chosen, text, from_box);
        let owned = |k: &str, t: Option<&str>| Some((k.to_owned(), t.map(str::to_owned)));
        assert_eq!(
            send(true, Some("1"), " why ", false),
            owned("1", Some("why"))
        );
        assert_eq!(send(true, Some("1"), "why", true), owned("1", Some("why")));
        assert_eq!(send(true, None, "mine", true), owned("other", Some("mine")));
        assert_eq!(
            send(true, None, "mine", false),
            None,
            "Enter needs a choice"
        );
        assert_eq!(send(true, None, "  ", true), None);
        assert_eq!(send(false, Some("keep"), "x", false), owned("keep", None));
        assert_eq!(send(false, None, "x", true), None);
    }

    fn rows(keys: &[&str], recommended: &str) -> Vec<OptionRow> {
        keys.iter()
            .map(|k| {
                OptionRow::from(&CardOption {
                    key: (*k).into(),
                    label: (*k).into(),
                    recommended: *k == recommended,
                    ..Default::default()
                })
            })
            .collect()
    }

    #[test]
    fn the_default_is_marked_and_not_chosen() {
        let mut c = card(CardKind::Decision, "d", 0, None);
        c.options = ["1", "2"]
            .map(|k| CardOption {
                key: k.into(),
                label: k.into(),
                recommended: k == "2",
                ..Default::default()
            })
            .to_vec();
        let v = card_view(&c, false, at(0));
        let tags: Vec<_> = v.rows.iter().map(OptionRow::tag).collect();
        assert_eq!(tags, [None, Some("default")]);
        assert_eq!(v.chosen, None);
        assert_eq!(effective_choice(&v.rows, None), None);
        assert_eq!(effective_choice(&v.rows, Some("9")), None);
        assert_eq!(effective_choice(&v.rows, Some("1")).as_deref(), Some("1"));
    }

    #[test]
    fn arrows_move_the_choice_and_stop_at_the_ends() {
        let three = rows(&["1", "2", "3"], "2");
        let to = |from, by| stepped(&three, from, by);
        assert_eq!(to(Some("2"), 1).as_deref(), Some("3"));
        assert_eq!(to(Some("3"), 1).as_deref(), Some("3"));
        assert_eq!(to(Some("1"), -1).as_deref(), Some("1"));
        assert_eq!(to(None, 1).as_deref(), Some("2"));
        let none = rows(&["1", "2", "3"], "");
        assert_eq!(stepped(&none, None, 1).as_deref(), Some("1"));
        assert_eq!(stepped(&[], None, 1), None);
    }

    #[test]
    fn the_other_answers_are_as_before() {
        let owned = |k: &str, t: Option<&str>| Some((k.to_owned(), t.map(str::to_owned)));
        assert_eq!(
            answer_for(true, How::Other, None, " rather not "),
            owned("other", Some("rather not"))
        );
        assert_eq!(
            answer_for(true, How::Decline, None, ""),
            owned("decline", None)
        );
        assert_eq!(answer_for(true, How::Send, Some("2"), ""), owned("2", None));
        assert_eq!(answer_for(false, How::Decline, None, ""), None);
    }

    #[test]
    fn put_aside_cards_leave_the_count_and_an_answered_card_stays_folded() {
        let mut aside = card(CardKind::Decision, "aside", 0, None);
        aside.put_aside = true;
        let mut done = card(CardKind::Decision, "done", 10, None);
        done.answer = Some("Keep it.".into());
        done.body_md = "Detail".into();
        done.meta = serde_json::json!({"type": DECISION_META});
        done.options = vec![CardOption {
            key: "1".into(),
            label: "Keep".into(),
            ..Default::default()
        }];
        done.resolved = Some(Resolution {
            option_key: "1".into(),
            at: at(20),
            text: Some("not yet".into()),
        });
        let cards = vec![aside, done];
        assert_eq!(open_counts(&cards), (0, 0));
        let mut state = PanelState::default();
        assert_eq!(visible(&cards, &state, None).len(), 1);
        state.answered.insert("done".into());
        assert_eq!(visible(&cards, &state, None).len(), 2);
        let v = card_view(&cards[1], false, at(30));
        assert_eq!(v.resolved.as_deref(), Some("Keep. Note: not yet"));
        assert_eq!((v.answer, v.evidence), (None, None));
        assert!(v.body.text.is_empty() && v.rows.is_empty());
        assert!(card_view(&cards[0], false, at(30)).put_aside);
    }

    fn facts(checks: (u64, u64, u64), unmergeable: bool) -> PrFacts {
        PrFacts {
            repo: "owner/sample".into(),
            number: 7,
            title: "Sample change".into(),
            base: "main".into(),
            head: "abc".into(),
            added: 12,
            removed: 3,
            files: 2,
            checks: Checks {
                passed: checks.0,
                failed: checks.1,
                pending: checks.2,
            },
            unmergeable,
            ..PrFacts::default()
        }
    }

    #[test]
    fn merge_is_off_with_its_reason_in_words() {
        let states = [
            ((2, 0, 0), false, "2 checks passed", None),
            ((0, 0, 0), false, "No checks", None),
            (
                (1, 1, 0),
                false,
                "1 failed, 1 passed",
                Some("1 check failed."),
            ),
            (
                (0, 0, 2),
                false,
                "2 running",
                Some("2 checks still running."),
            ),
            (
                (1, 0, 0),
                true,
                "1 check passed",
                Some("GitHub says it cannot be merged."),
            ),
        ];
        for (checks, unmergeable, words, why) in states {
            let card = pr_card::new_card("/w", &facts(checks, unmergeable));
            let view = card_view(&card, false, at(0));
            let lines = view.pr.expect("a pull request");
            assert!(lines.facts.starts_with(words), "{}", lines.facts);
            assert_eq!(lines.blocked.as_deref(), why);
            assert_eq!(
                pr_says(&lines, &view.options, None).is_none(),
                why.is_some()
            );
            assert!(view.primary.is_none() && view.rows.is_empty());
        }
    }

    #[test]
    fn a_pull_request_card_says_what_the_pointed_button_does() {
        let card = pr_card::new_card("/w", &facts((1, 0, 0), false));
        let view = card_view(&card, false, at(0));
        let mut lines = view.pr.expect("a pull request");
        assert_eq!(
            lines.facts,
            "1 check passed \u{b7} owner/sample #7 \u{b7} into main \u{b7} +12 \u{2212}3 in 2 files"
        );
        assert_eq!(view.label, Label::Pr);
        assert!(lines.before.is_none() && lines.after.is_none());
        let says = |l: &PrLines, key| pr_says(l, &view.options, key).unwrap_or_default();
        assert!(says(&lines, None).starts_with("Merges"));
        assert!(says(&lines, Some(pr_card::DISCARD)).starts_with("Closes"));
        lines.armed = true;
        assert!(says(&lines, None).starts_with("Press M"));
    }

    #[test]
    fn a_narrow_panel_puts_before_above_after() {
        assert_eq!(picture_width(400.0, 8.0, false), 196.0);
        assert_eq!(picture_width(300.0, 8.0, false), 300.0);
        assert_eq!(picture_width(400.0, 8.0, true), 400.0);
    }

    #[test]
    fn a_replaced_card_is_followed_to_the_one_that_took_its_place() {
        let mut old = card(CardKind::Decision, "old", 5, None);
        old.session = Some(SessionId::parse("sample-session-1").unwrap());
        let mut new = old.clone();
        new.id = "new".into();
        old.resolved = Some(Resolution {
            option_key: REPLACED.into(),
            at: at(9),
            text: None,
        });
        let mut other = new.clone();
        other.id = "other".into();
        other.created = at(6);
        let cards = [old.clone(), other, new];
        assert_eq!(successor(&old, &cards).map(|c| c.id.as_str()), Some("new"));
        assert!(successor(&cards[1], &cards).is_none());
    }

    #[test]
    fn a_passed_card_shows_the_answer_and_why() {
        let mut c = card(CardKind::Decision, "p", 0, None);
        c.meta = serde_json::json!({"passed_reason": "session_ended"});
        c.resolved = Some(Resolution {
            option_key: "passed".into(),
            text: Some("yes".into()),
            at: at(1),
        });
        assert_eq!(
            answer_given(&c).as_deref(),
            Some("Passed: yes. Session ended")
        );
        c.meta = serde_json::json!({"type": "drift", "passed_reason": "ticket_closed"});
        c.resolved = Some(Resolution {
            option_key: "passed".into(),
            text: None,
            at: at(1),
        });
        assert_eq!(answer_given(&c).as_deref(), Some("Passed. Ticket closed"));
    }
}
