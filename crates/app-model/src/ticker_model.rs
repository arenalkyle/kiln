//! The status bar's view model (pure, no GPUI): which chips the strip shows, what each one
//! lists in the card panel, and when a chip has something new.
//! Order: Sessions that need you, open Decision cards, open Info cards, cards put aside, Tickets
//! awaiting you.
//! A chip with nothing to show is not there. Usage is [`crate::status_bar_model`]'s.

use std::collections::{BTreeMap, HashMap, HashSet};

use kiln_core::attention::{SessionAttention, WaitKind};
use kiln_core::cards::{Card, CardKind, counts};
use kiln_core::terminal::{Signal, TerminalId};
use kiln_core::time::OffsetDateTime;

use crate::cards_model::{CardFilter, PanelTarget, is_put_aside, open_counts};
use crate::chips::Chip;

/// What a Session waits on the user for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitingFor {
    Permission,
    Answer,
    Decision,
}

impl WaitingFor {
    pub fn words(self) -> &'static str {
        match self {
            Self::Permission => "needs permission",
            Self::Answer => "has a question",
            Self::Decision => "has a decision for you",
        }
    }
}

/// The status report wins over the hook events; an open Decision card counts when neither says
/// the agent waits. `reported` is the last signal of a terminal that reports its status.
pub fn resolve(
    kind: Launch,
    reported: Option<Signal>,
    hooks: Option<&SessionAttention>,
    cards: &[Card],
    session: Option<&str>,
) -> Option<WaitingFor> {
    if kind != Launch::Claude {
        return None;
    }
    let live = match reported {
        Some(Signal::NeedsPermission) => Some(WaitingFor::Permission),
        Some(Signal::NeedsInput) => Some(WaitingFor::Answer),
        Some(_) => None,
        None => hooks.and_then(from_hooks),
    };
    live.or_else(|| {
        let session = session?;
        cards
            .iter()
            .any(|c| {
                c.kind == CardKind::Decision
                    && c.is_open()
                    && !c.put_aside
                    && c.session.as_ref().is_some_and(|s| s.to_string() == session)
            })
            .then_some(WaitingFor::Decision)
    })
}

/// At `WaitKind::Input => a`: The reminder that a turn ended is no activity, so it is newer than
/// the last one.
fn from_hooks(a: &SessionAttention) -> Option<WaitingFor> {
    let w = a.waiting.as_ref()?;
    match w.kind {
        WaitKind::Permission => Some(WaitingFor::Permission),
        WaitKind::Input => a
            .last_activity
            .is_some_and(|at| at >= w.since)
            .then_some(WaitingFor::Answer),
    }
}

/// What a button of the bar starts, and what a terminal is at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// A shell with the agent command typed into it.
    Claude,
    Shell,
}

impl Launch {
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Shell => "Shell",
        }
    }
}

/// Chip IDs (element IDs, pulse keys and where the panel grows from).
pub const NEEDS: &str = "needs";
pub const DECISIONS: &str = "decisions";
pub const INFO: &str = "info";
pub const PUT_ASIDE: &str = "put-aside";
pub const INBOX: &str = "inbox";
pub const TICKETS: &str = "tickets";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    /// Waiting on you (a permission prompt or a question).
    Waiting,
}

/// What a click on an item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickerAction {
    /// Grow the card panel out of the card button, showing this.
    Open(PanelTarget),
}

/// Item kinds in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TickerKind {
    NeedsYou,
    Decisions,
    Info,
    PutAside,
    Tickets,
    Inbox,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickerItem {
    /// Stable across rebuilds (element ID).
    pub id: String,
    pub kind: TickerKind,
    pub text: String,
    pub dot: Option<Dot>,
    pub action: TickerAction,
    /// Drawn filled with the accent: this one waits on you now.
    pub emphasis: bool,
}

/// What the status bar is built from.
pub struct TickerInput<'a> {
    /// The running Sessions of this process (see [`crate::chips::build`]), oldest first.
    pub chips: &'a [Chip],
    pub attention: &'a HashMap<String, SessionAttention>,
    /// What each waiting Session waits for, by Session ID: the rule of the Session bar
    /// (`waiting`).
    pub waiting: &'a HashMap<String, WaitingFor>,
    pub cards: &'a [Card],
    /// The IDs of the unseen entries of the inbox.
    pub unseen: &'a [String],
    /// Settings has Tickets on.
    pub tickets: bool,
}

/// A Session that waits on the user: a permission prompt, a question or a Decision card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsRow {
    pub session: String,
    pub terminal: TerminalId,
    /// The Ticket or External ticket ID, or "Scratch".
    pub label: String,
    pub message: String,
    /// Changes with each new wait of the same Session.
    key: String,
    what: WaitingFor,
}

impl NeedsRow {
    /// What it waits for, and what tells this wait from the next one.
    pub fn wait(&self) -> (WaitingFor, &str) {
        (self.what, &self.key)
    }
}

/// A Ticket that waits on you.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketRow {
    pub id: String,
    pub title: String,
    /// Why it waits, in words.
    pub why: String,
    /// The terminal of the Session that waits.
    pub terminal: Option<TerminalId>,
    /// Kiln's own Ticket, which the sidebar can open (an External ticket it cannot).
    pub local: bool,
}

/// Waiting Sessions, longest wait first. A wait only a status report knows of has no start
/// time and comes last.
pub fn needs_you(input: &TickerInput<'_>) -> Vec<NeedsRow> {
    let mut rows: Vec<_> = input
        .chips
        .iter()
        .filter_map(|c| {
            let what = *input.waiting.get(&c.session)?;
            let (since, message, mark) = wait_facts(input, &c.session, what);
            let row = NeedsRow {
                session: c.session.clone(),
                terminal: c.terminal,
                label: c.label.clone(),
                message,
                key: format!("{} {mark}", c.session),
                what,
            };
            Some((since, row))
        })
        .collect();
    rows.sort_by_key(|(since, _)| (since.is_none(), *since));
    rows.into_iter().map(|(_, row)| row).collect()
}

/// The waits that are answered at the terminal. A decision is its card, listed by itself.
pub fn without_decisions(rows: Vec<NeedsRow>) -> Vec<NeedsRow> {
    rows.into_iter()
        .filter(|r| r.what != WaitingFor::Decision)
        .collect()
}

/// When a wait began, what it says and what tells it from the next one.
fn wait_facts(
    input: &TickerInput<'_>,
    session: &str,
    what: WaitingFor,
) -> (Option<OffsetDateTime>, String, String) {
    if what == WaitingFor::Decision {
        let card = input
            .cards
            .iter()
            .filter(|c| {
                c.kind == CardKind::Decision
                    && c.is_open()
                    && !c.put_aside
                    && c.session.as_ref().is_some_and(|s| s.to_string() == session)
            })
            .min_by_key(|c| c.created);
        if let Some(c) = card {
            return (Some(c.created), c.title.clone(), c.id.clone());
        }
    } else if let Some(w) = input
        .attention
        .get(session)
        .and_then(|a| a.waiting.as_ref())
    {
        return (Some(w.since), w.message.clone(), w.since.to_string());
    }
    (None, what.words().to_owned(), what.words().to_owned())
}

/// Tickets whose Session waits at a permission prompt or a question, or that have an open
/// Decision card, by ID. None while Tickets are off.
pub fn tickets_awaiting(input: &TickerInput<'_>) -> Vec<TicketRow> {
    if !input.tickets {
        return Vec::new();
    }
    let mut rows: BTreeMap<String, TicketRow> = BTreeMap::new();
    for c in input.chips {
        let Some(id) = c.binding.id() else { continue };
        if !matches!(
            input.waiting.get(&c.session),
            Some(WaitingFor::Permission | WaitingFor::Answer)
        ) {
            continue;
        }
        rows.entry(id.to_ascii_lowercase())
            .or_insert_with(|| TicketRow {
                id: id.to_owned(),
                title: c.title.clone(),
                why: "Waits for your answer".to_owned(),
                terminal: Some(c.terminal),
                local: matches!(c.binding, kiln_core::session::Binding::Ticket(_)),
            });
    }
    let mut decisions: BTreeMap<String, (&str, usize)> = BTreeMap::new();
    for card in input.cards {
        if card.is_open()
            && !card.put_aside
            && card.kind == CardKind::Decision
            && let Some(t) = &card.ticket
        {
            decisions.entry(t.to_ascii_lowercase()).or_insert((t, 0)).1 += 1;
        }
    }
    for (key, (id, n)) in decisions {
        let text = format!("{n} decision{} open", if n == 1 { "" } else { "s" });
        rows.entry(key)
            .and_modify(|r| r.why = format!("{} \u{b7} {text}", r.why))
            .or_insert_with(|| TicketRow {
                id: id.to_owned(),
                title: String::new(),
                why: text.clone(),
                terminal: None,
                local: true,
            });
    }
    rows.into_values().collect()
}

/// At `let aside = input.cards.iter().filter(|c| …`: Not counted as open, but the way back to them.
pub fn build(input: &TickerInput<'_>) -> Vec<TickerItem> {
    let mut items: Vec<TickerItem> = Vec::new();
    let waiting = needs_you(input);
    if let Some(first) = waiting.first() {
        let who = match waiting.len() {
            1 => first.label.clone(),
            n => n.to_string(),
        };
        items.push(TickerItem {
            id: NEEDS.into(),
            kind: TickerKind::NeedsYou,
            text: format!("Needs you \u{b7} {who}"),
            dot: Some(Dot::Waiting),
            action: TickerAction::Open(PanelTarget::NeedsYou),
            emphasis: true,
        });
    }

    let (decisions, infos) = open_counts(input.cards);
    if decisions > 0 {
        items.push(TickerItem {
            id: DECISIONS.into(),
            kind: TickerKind::Decisions,
            text: format!(
                "{decisions} decision{}",
                if decisions == 1 { "" } else { "s" }
            ),
            dot: None,
            action: TickerAction::Open(PanelTarget::Cards(CardFilter::Decisions)),
            emphasis: false,
        });
    }
    if !input.unseen.is_empty() {
        items.push(TickerItem {
            id: INBOX.into(),
            kind: TickerKind::Inbox,
            text: format!("{} unseen", input.unseen.len()),
            dot: None,
            action: TickerAction::Open(PanelTarget::Inbox),
            emphasis: false,
        });
    }
    if infos > 0 {
        items.push(TickerItem {
            id: INFO.into(),
            kind: TickerKind::Info,
            text: format!("{infos} info"),
            dot: None,
            action: TickerAction::Open(PanelTarget::Cards(CardFilter::Info)),
            emphasis: false,
        });
    }
    let aside = input.cards.iter().filter(|c| is_put_aside(c)).count();
    if aside > 0 {
        items.push(TickerItem {
            id: PUT_ASIDE.into(),
            kind: TickerKind::PutAside,
            text: format!("{aside} put aside"),
            dot: None,
            action: TickerAction::Open(PanelTarget::Cards(CardFilter::All)),
            emphasis: false,
        });
    }
    let tickets = tickets_awaiting(input).len();
    if tickets > 0 {
        items.push(TickerItem {
            id: TICKETS.into(),
            kind: TickerKind::Tickets,
            text: format!(
                "{tickets} Ticket{} awaiting",
                if tickets == 1 { "" } else { "s" }
            ),
            dot: None,
            action: TickerAction::Open(PanelTarget::Tickets),
            emphasis: false,
        });
    }
    items
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardButton {
    pub text: Option<String>,
    pub name: String,
    pub emphasis: bool,
    pub target: PanelTarget,
}

pub fn card_button(items: &[TickerItem]) -> CardButton {
    let first = items.first();
    let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
    CardButton {
        text: first.map(|i| i.text.clone()),
        name: if texts.is_empty() {
            "Cards".to_owned()
        } else {
            format!("Cards: {}", texts.join(", "))
        },
        emphasis: first.is_some_and(|i| i.emphasis),
        target: first.map_or(PanelTarget::Cards(CardFilter::All), |i| {
            let TickerAction::Open(target) = i.action;
            target
        }),
    }
}

/// What each chip holds now, by chip ID.
pub type ChipKeys = HashMap<&'static str, HashSet<String>>;

pub fn chip_keys(input: &TickerInput<'_>) -> ChipKeys {
    let open = |kind: CardKind| {
        input
            .cards
            .iter()
            .filter(|c| counts(c) && c.kind == kind)
            .map(|c| c.id.clone())
            .collect()
    };
    HashMap::from([
        (NEEDS, needs_you(input).into_iter().map(|r| r.key).collect()),
        (DECISIONS, open(CardKind::Decision)),
        (INBOX, input.unseen.iter().cloned().collect()),
        (INFO, open(CardKind::Info)),
        (
            TICKETS,
            tickets_awaiting(input)
                .into_iter()
                .map(|r| r.id.to_ascii_lowercase())
                .collect(),
        ),
    ])
}

/// Remembers what the chips held, to tell which of them got something new.
#[derive(Debug, Default)]
pub struct Arrivals {
    seen: Option<ChipKeys>,
}

impl Arrivals {
    /// The chips that hold something they did not hold the last time. The first call only
    /// remembers: what was there at launch is not news.
    pub fn update(&mut self, now: ChipKeys) -> Vec<&'static str> {
        let new = self.seen.as_ref().map_or_else(Vec::new, |seen| {
            now.iter()
                .filter(|(chip, keys)| {
                    keys.iter()
                        .any(|k| !seen.get(*chip).is_some_and(|s| s.contains(k)))
                })
                .map(|(chip, _)| *chip)
                .collect()
        });
        self.seen = Some(now);
        new
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use kiln_core::attention::{AttentionTracker, WaitKind, Waiting};
    use kiln_core::cards::Resolution;
    use kiln_core::events::parse_line;
    use kiln_core::session::{Binding, SessionId, SessionState};
    use kiln_core::windows::MAIN_WINDOW;

    fn at(secs: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_800_000_000 + secs).unwrap()
    }

    fn chip(session: &str, label: &str, terminal: u64) -> Chip {
        Chip {
            session: session.into(),
            terminal: TerminalId(terminal),
            window: MAIN_WINDOW,
            binding: Binding::Scratch,
            label: label.into(),
            title: String::new(),
            state: SessionState::Running,
        }
    }

    fn card(id: &str, kind: CardKind, resolved: bool) -> Card {
        let mut c = Card::new(kind, id, "ws");
        c.id = id.into();
        c.created = at(0);
        c.resolved = resolved.then(|| Resolution {
            option_key: "ok".into(),
            at: at(1),
            text: None,
        });
        c
    }

    fn waiting(since: i64, message: &str) -> SessionAttention {
        SessionAttention {
            waiting: Some(Waiting {
                kind: WaitKind::Permission,
                message: message.into(),
                since: at(since),
            }),
            idle: false,
            last_activity: Some(at(since)),
            ..SessionAttention::default()
        }
    }

    /// The waits by the Session bar's rule, for Claude Sessions without a status report.
    fn waits(
        chips: &[Chip],
        attention: &HashMap<String, SessionAttention>,
        cards: &[Card],
    ) -> HashMap<String, WaitingFor> {
        chips
            .iter()
            .filter_map(|c| {
                let what = resolve(
                    Launch::Claude,
                    None,
                    attention.get(&c.session),
                    cards,
                    Some(&c.session),
                )?;
                Some((c.session.clone(), what))
            })
            .collect()
    }

    fn input<'a>(
        chips: &'a [Chip],
        attention: &'a HashMap<String, SessionAttention>,
        cards: &'a [Card],
    ) -> TickerInput<'a> {
        TickerInput {
            chips,
            attention,
            waiting: Box::leak(Box::new(waits(chips, attention, cards))),
            cards,
            unseen: &[],
            tickets: true,
        }
    }

    fn ticket_chip(session: &str, id: &str, terminal: u64) -> Chip {
        let mut c = chip(session, id, terminal);
        c.binding = Binding::Ticket(id.into());
        c
    }

    fn idle(idle: bool) -> SessionAttention {
        SessionAttention {
            idle,
            ..SessionAttention::default()
        }
    }

    #[test]
    fn chips_come_in_the_decided_order() {
        let chips = [chip("a", "Scratch", 1), ticket_chip("b", "kiln-2", 2)];
        let attention = HashMap::from([
            ("a".to_owned(), waiting(10, "Allow Bash?")),
            ("b".to_owned(), waiting(20, "Allow Edit?")),
        ]);
        let cards = [
            card("1", CardKind::Info, false),
            card("2", CardKind::Decision, false),
            card("3", CardKind::Decision, true),
        ];
        let items = build(&input(&chips, &attention, &cards));
        let got: Vec<(TickerKind, &str)> =
            items.iter().map(|i| (i.kind, i.text.as_str())).collect();
        assert_eq!(
            got[..],
            [
                (TickerKind::NeedsYou, "Needs you \u{b7} 2"),
                (TickerKind::Decisions, "1 decision"),
                (TickerKind::Info, "1 info"),
                (TickerKind::Tickets, "1 Ticket awaiting"),
            ]
        );
        assert_eq!(got.len(), 4);
        assert!(items[0].emphasis);
    }

    #[test]
    fn nothing_to_show_makes_no_chips() {
        let chips = [chip("a", "Scratch", 1)];
        let attention = HashMap::from([("a".to_owned(), idle(true))]);
        let cards = [card("3", CardKind::Decision, true)];
        assert!(build(&input(&chips, &attention, &cards)).is_empty());
    }

    #[test]
    fn a_card_put_aside_keeps_a_quiet_way_back_and_awaits_nothing() {
        let mut aside = card("1", CardKind::Decision, false);
        aside.put_aside = true;
        aside.ticket = Some("kiln-1".into());
        let cards = [aside];
        let none = HashMap::new();
        let i = input(&[], &none, &cards);
        let items = build(&i);
        assert_eq!(items.len(), 1);
        assert_eq!(
            (items[0].kind, items[0].text.as_str(), items[0].emphasis),
            (TickerKind::PutAside, "1 put aside", false)
        );
        assert!(tickets_awaiting(&i).is_empty());
    }

    #[test]
    fn an_empty_card_button_is_the_icon_alone() {
        let button = card_button(&[]);
        assert_eq!(
            button,
            CardButton {
                text: None,
                name: "Cards".into(),
                emphasis: false,
                target: PanelTarget::Cards(CardFilter::All),
            }
        );
    }

    #[test]
    fn the_card_button_names_the_most_urgent_and_lists_the_rest() {
        let chips = [chip("a", "Scratch", 1), chip("b", "Scratch", 2)];
        let attention = HashMap::from([
            ("a".to_owned(), waiting(10, "Allow Bash?")),
            ("b".to_owned(), waiting(20, "Allow Edit?")),
        ]);
        let cards = [
            card("1", CardKind::Info, false),
            card("2", CardKind::Decision, false),
        ];
        let button = card_button(&build(&input(&chips, &attention, &cards)));
        assert_eq!(
            button,
            CardButton {
                text: Some("Needs you \u{b7} 2".into()),
                name: "Cards: Needs you \u{b7} 2, 1 decision, 1 info".into(),
                emphasis: true,
                target: PanelTarget::NeedsYou,
            }
        );
    }

    #[test]
    fn info_alone_opens_on_info() {
        let cards = [card("1", CardKind::Info, false)];
        let none = HashMap::new();
        let button = card_button(&build(&input(&[], &none, &cards)));
        assert_eq!(button.text.as_deref(), Some("1 info"));
        assert!(!button.emphasis);
        assert_eq!(button.target, PanelTarget::Cards(CardFilter::Info));
    }

    #[test]
    fn several_waiting_sessions_are_counted_longest_wait_first() {
        let chips = [chip("a", "Scratch", 1), chip("b", "kiln-2", 2)];
        let attention = HashMap::from([
            ("a".to_owned(), waiting(20, "later")),
            ("b".to_owned(), waiting(10, "first")),
        ]);
        let rows = needs_you(&input(&chips, &attention, &[]));
        assert_eq!(rows[0].message, "first");
        let items = build(&input(&chips, &attention, &[]));
        assert_eq!(items[0].text, "Needs you \u{b7} 2");
    }

    /// What the tracker makes of the hook events, `(second, hook event, extra fields)`.
    fn tracked(events: &[(u32, &str, &str)]) -> SessionAttention {
        let mut t = AttentionTracker::default();
        for (sec, event, extra) in events {
            let line = format!(
                r#"{{"v":1,"ts":"2026-12-21T10:00:{sec:02}.000Z","session":"a","payload":{{"session_id":"c","hook_event_name":"{event}"{extra}}}}}"#
            );
            t.push(&parse_line(&line).unwrap());
        }
        t.state().clone()
    }

    fn needs_chips(attention: SessionAttention, cards: &[Card], session: &str) -> usize {
        let chips = [chip(session, "Scratch", 1)];
        let attention = HashMap::from([(session.to_owned(), attention)]);
        build(&input(&chips, &attention, cards))
            .iter()
            .filter(|i| i.kind == TickerKind::NeedsYou)
            .count()
    }

    #[test]
    fn only_a_prompt_a_question_or_a_card_needs_you() {
        const IDLE: &str =
            r#","notification_type":"idle_prompt","message":"Claude is waiting for your input""#;
        const ASK: &str = r#","notification_type":"permission_prompt","message":"Claude needs your permission to use Bash""#;
        const QUESTION: &str = r#","notification_type":"elicitation_dialog","message":"Which?""#;
        const TOOL: &str = r#","tool_name":"Bash","tool_input":{}"#;
        let none = |events: &[(u32, &str, &str)]| needs_chips(tracked(events), &[], "a");

        assert_eq!(none(&[(1, "Notification", IDLE)]), 0);
        assert_eq!(
            none(&[
                (1, "PreToolUse", TOOL),
                (2, "Notification", ASK),
                (3, "PostToolUse", TOOL),
                (4, "Stop", ""),
                (59, "Notification", IDLE),
            ]),
            0
        );
        assert_eq!(
            none(&[
                (1, "SessionStart", r#","source":"resume""#),
                (59, "Notification", IDLE),
            ]),
            0
        );
        assert_eq!(
            none(&[(1, "PreToolUse", TOOL), (2, "Notification", ASK)]),
            1
        );
        assert_eq!(
            none(&[(1, "PreToolUse", TOOL), (2, "Notification", QUESTION)]),
            1
        );

        let session = SessionId::generate();
        let mut decision = card("1", CardKind::Decision, false);
        decision.session = Some(session.clone());
        let id = session.to_string();
        let cards = [decision];
        assert_eq!(needs_chips(SessionAttention::default(), &cards, &id), 1);
        let chips = [chip(&id, "Scratch", 1)];
        let attention = HashMap::new();
        let rows = needs_you(&input(&chips, &attention, &cards));
        assert_eq!(rows[0].message, "1");
        assert!(without_decisions(rows).is_empty(), "its card stands for it");
        let asked = HashMap::from([(id.clone(), tracked(&[(1, "Notification", QUESTION)]))]);
        let rows = needs_you(&input(&chips, &asked, &[]));
        assert_eq!(without_decisions(rows).len(), 1);
        let mut aside = cards;
        aside[0].put_aside = true;
        assert_eq!(needs_chips(SessionAttention::default(), &aside, &id), 0);
    }

    #[test]
    fn tickets_await_on_a_question_or_a_decision_and_never_while_off() {
        let chips = [ticket_chip("a", "kiln-1", 1), ticket_chip("b", "kiln-2", 2)];
        let attention = HashMap::from([
            ("a".to_owned(), idle(true)),
            ("b".to_owned(), waiting(10, "Allow?")),
        ]);
        let mut decision = card("1", CardKind::Decision, false);
        decision.ticket = Some("KILN-2".into());
        let mut other = card("2", CardKind::Decision, false);
        other.ticket = Some("kiln-3".into());
        let cards = [decision, other];
        let mut i = input(&chips, &attention, &cards);
        let got: Vec<(String, String, bool)> = tickets_awaiting(&i)
            .into_iter()
            .map(|r| (r.id, r.why, r.terminal.is_some()))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "kiln-2".to_owned(),
                    "Waits for your answer \u{b7} 1 decision open".to_owned(),
                    true
                ),
                ("kiln-3".to_owned(), "1 decision open".to_owned(), false),
            ]
        );
        i.tickets = false;
        assert!(tickets_awaiting(&i).is_empty());
    }

    #[test]
    fn an_unfinished_tree_card_is_in_no_chip() {
        use kiln_core::result_record::{ResultRecord, TreeState};

        let mut tree = card("1", CardKind::Info, false);
        tree.result = Some(ResultRecord {
            tree: Some(TreeState::default()),
            ..ResultRecord::default()
        });
        let cards = [tree];
        let keys = chip_keys(&input(&[], &HashMap::new(), &cards));
        assert!(keys[INFO].is_empty());
    }

    /// At `let again = HashMap::from([("a".to_owned(), …`: The same Session asking again is news
    /// again.
    #[test]
    fn only_new_items_pulse_their_chip() {
        let chips = [chip("a", "Scratch", 1)];
        let none = HashMap::new();
        let one = [card("1", CardKind::Decision, false)];
        let two = [
            card("1", CardKind::Decision, false),
            card("2", CardKind::Info, false),
        ];
        let mut arrivals = Arrivals::default();
        let keys = |cards: &[Card], attention: &HashMap<String, SessionAttention>| {
            chip_keys(&input(&chips, attention, cards))
        };
        assert!(arrivals.update(keys(&one, &none)).is_empty(), "at launch");
        assert_eq!(arrivals.update(keys(&two, &none)), [INFO]);
        assert!(arrivals.update(keys(&one, &none)).is_empty(), "one left");
        let first = HashMap::from([("a".to_owned(), waiting(10, "Allow?"))]);
        assert_eq!(arrivals.update(keys(&one, &first)), [NEEDS]);
        let again = HashMap::from([("a".to_owned(), waiting(20, "Allow?"))]);
        assert_eq!(arrivals.update(keys(&one, &again)), [NEEDS]);
    }
}
