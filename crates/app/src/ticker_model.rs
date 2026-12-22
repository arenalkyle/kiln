//! The status bar's view model (pure, no GPUI): which chips the strip shows, what each one
//! lists in the card panel, and when a chip has something new.
//! Order: Sessions that need you, open Decision cards, open Info cards, Tickets awaiting you,
//! usage. A chip with nothing to show is not there.

use std::collections::{BTreeMap, HashMap, HashSet};

use kiln_core::attention::SessionAttention;
use kiln_core::cards::{Card, CardKind};
use kiln_core::terminal::TerminalId;
use kiln_core::usage::UsageReport;

use crate::cards_model::{CardFilter, PanelTarget, open_counts};
use crate::chips::Chip;

/// Chip IDs (element IDs, pulse keys and where the panel grows from).
pub const NEEDS: &str = "needs";
pub const DECISIONS: &str = "decisions";
pub const INFO: &str = "info";
pub const TICKETS: &str = "tickets";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    /// Waiting on you (a permission prompt or a question).
    Waiting,
}

/// What a click on an item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickerAction {
    /// Grow the card panel out of the chip, showing this.
    Open(PanelTarget),
    None,
}

/// Item kinds in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TickerKind {
    NeedsYou,
    Decisions,
    Info,
    Tickets,
    Usage,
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
    pub cards: &'a [Card],
    pub usage: &'a UsageReport,
    /// Settings has Tickets on.
    pub tickets: bool,
}

/// A Session stopped at a permission prompt or a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsRow {
    pub session: String,
    pub terminal: TerminalId,
    /// The Ticket or External ticket ID, or "Scratch".
    pub label: String,
    pub message: String,
    /// Changes with each new wait of the same Session.
    key: String,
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

/// Waiting Sessions, longest wait first.
pub fn needs_you(chips: &[Chip], attention: &HashMap<String, SessionAttention>) -> Vec<NeedsRow> {
    let mut waiting: Vec<_> = chips
        .iter()
        .filter_map(|c| Some((c, attention.get(&c.session)?.waiting.as_ref()?)))
        .collect();
    waiting.sort_by_key(|(_, w)| w.since);
    waiting
        .into_iter()
        .map(|(c, w)| NeedsRow {
            session: c.session.clone(),
            terminal: c.terminal,
            label: c.label.clone(),
            message: w.message.clone(),
            key: format!("{} {}", c.session, w.since),
        })
        .collect()
}

/// Tickets whose Session waits for you (a prompt, or its turn is over) or that have an open
/// Decision card, by ID. None while Tickets are off.
pub fn tickets_awaiting(input: &TickerInput<'_>) -> Vec<TicketRow> {
    if !input.tickets {
        return Vec::new();
    }
    let mut rows: BTreeMap<String, TicketRow> = BTreeMap::new();
    for c in input.chips {
        let Some(id) = c.binding.id() else { continue };
        let Some(a) = input.attention.get(&c.session) else {
            continue;
        };
        let why = if a.waiting.is_some() {
            "Waits for your answer"
        } else if a.idle {
            "Waits for your next step"
        } else {
            continue;
        };
        rows.entry(id.to_ascii_lowercase())
            .or_insert_with(|| TicketRow {
                id: id.to_owned(),
                title: c.title.clone(),
                why: why.to_owned(),
                terminal: Some(c.terminal),
                local: matches!(c.binding, kiln_core::session::Binding::Ticket(_)),
            });
    }
    let mut decisions: BTreeMap<String, (&str, usize)> = BTreeMap::new();
    for card in input.cards {
        if card.is_open()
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

pub fn build(input: &TickerInput<'_>) -> Vec<TickerItem> {
    let mut items: Vec<TickerItem> = Vec::new();
    let waiting = needs_you(input.chips, input.attention);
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
    if input.usage.total.week.total() > 0 {
        items.push(TickerItem {
            id: "usage".into(),
            kind: TickerKind::Usage,
            text: input.usage.compact(),
            dot: None,
            action: TickerAction::None,
            emphasis: false,
        });
    }
    items
}

/// What each chip holds now, by chip ID.
pub type ChipKeys = HashMap<&'static str, HashSet<String>>;

pub fn chip_keys(input: &TickerInput<'_>) -> ChipKeys {
    let open = |kind: CardKind| {
        input
            .cards
            .iter()
            .filter(|c| c.is_open() && c.kind == kind)
            .map(|c| c.id.clone())
            .collect()
    };
    HashMap::from([
        (
            NEEDS,
            needs_you(input.chips, input.attention)
                .into_iter()
                .map(|r| r.key)
                .collect(),
        ),
        (DECISIONS, open(CardKind::Decision)),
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
    use kiln_core::attention::{WaitKind, Waiting};
    use kiln_core::cards::Resolution;
    use kiln_core::session::{Binding, SessionState};
    use kiln_core::time::OffsetDateTime;
    use kiln_core::usage::{Periods, Tokens};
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
            ..SessionAttention::default()
        }
    }

    fn usage(window: u64, week: u64) -> UsageReport {
        let t = |n| Tokens {
            output: n,
            ..Tokens::default()
        };
        UsageReport {
            total: Periods {
                today: t(window),
                window: t(window),
                week: t(week),
            },
            ..UsageReport::default()
        }
    }

    fn input<'a>(
        chips: &'a [Chip],
        attention: &'a HashMap<String, SessionAttention>,
        cards: &'a [Card],
        usage: &'a UsageReport,
    ) -> TickerInput<'a> {
        TickerInput {
            chips,
            attention,
            cards,
            usage,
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
            ("b".to_owned(), idle(true)),
        ]);
        let cards = [
            card("1", CardKind::Info, false),
            card("2", CardKind::Decision, false),
            card("3", CardKind::Decision, true),
        ];
        let usage = usage(10, 20);
        let items = build(&input(&chips, &attention, &cards, &usage));
        let got: Vec<(TickerKind, &str)> =
            items.iter().map(|i| (i.kind, i.text.as_str())).collect();
        assert_eq!(
            got[..4],
            [
                (TickerKind::NeedsYou, "Needs you \u{b7} Scratch"),
                (TickerKind::Decisions, "1 decision"),
                (TickerKind::Info, "1 info"),
                (TickerKind::Tickets, "1 Ticket awaiting"),
            ]
        );
        assert_eq!(got[4].0, TickerKind::Usage);
        assert!(items[0].emphasis);
        assert_eq!(items[4].action, TickerAction::None);
    }

    #[test]
    fn nothing_to_show_makes_no_chips() {
        let chips = [chip("a", "Scratch", 1)];
        let attention = HashMap::from([("a".to_owned(), idle(true))]);
        let cards = [card("3", CardKind::Decision, true)];
        let usage = usage(0, 0);
        assert!(build(&input(&chips, &attention, &cards, &usage)).is_empty());
    }

    #[test]
    fn several_waiting_sessions_are_counted_longest_wait_first() {
        let chips = [chip("a", "Scratch", 1), chip("b", "kiln-2", 2)];
        let attention = HashMap::from([
            ("a".to_owned(), waiting(20, "later")),
            ("b".to_owned(), waiting(10, "first")),
        ]);
        let rows = needs_you(&chips, &attention);
        assert_eq!(rows[0].message, "first");
        let usage = usage(0, 0);
        let items = build(&input(&chips, &attention, &[], &usage));
        assert_eq!(items[0].text, "Needs you \u{b7} 2");
    }

    #[test]
    fn tickets_await_on_an_idle_session_or_a_decision_and_never_while_off() {
        let chips = [ticket_chip("a", "kiln-1", 1), ticket_chip("b", "kiln-2", 2)];
        let attention =
            HashMap::from([("a".to_owned(), idle(false)), ("b".to_owned(), idle(true))]);
        let mut decision = card("1", CardKind::Decision, false);
        decision.ticket = Some("KILN-2".into());
        let mut other = card("2", CardKind::Decision, false);
        other.ticket = Some("kiln-3".into());
        let cards = [decision, other];
        let usage = usage(0, 0);
        let mut i = input(&chips, &attention, &cards, &usage);
        let got: Vec<(String, String, bool)> = tickets_awaiting(&i)
            .into_iter()
            .map(|r| (r.id, r.why, r.terminal.is_some()))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "kiln-2".to_owned(),
                    "Waits for your next step \u{b7} 1 decision open".to_owned(),
                    true
                ),
                ("kiln-3".to_owned(), "1 decision open".to_owned(), false),
            ]
        );
        i.tickets = false;
        assert!(tickets_awaiting(&i).is_empty());
    }

    #[test]
    fn only_new_items_pulse_their_chip() {
        let chips = [chip("a", "Scratch", 1)];
        let none = HashMap::new();
        let one = [card("1", CardKind::Decision, false)];
        let two = [
            card("1", CardKind::Decision, false),
            card("2", CardKind::Info, false),
        ];
        let usage = usage(0, 0);
        let mut arrivals = Arrivals::default();
        let keys = |cards: &[Card], attention: &HashMap<String, SessionAttention>| {
            chip_keys(&input(&chips, attention, cards, &usage))
        };
        assert!(arrivals.update(keys(&one, &none)).is_empty(), "at launch");
        assert_eq!(arrivals.update(keys(&two, &none)), [INFO]);
        assert!(arrivals.update(keys(&one, &none)).is_empty(), "one left");
        let first = HashMap::from([("a".to_owned(), waiting(10, "Allow?"))]);
        assert_eq!(arrivals.update(keys(&one, &first)), [NEEDS]);
        // The same Session asking again is news again.
        let again = HashMap::from([("a".to_owned(), waiting(20, "Allow?"))]);
        assert_eq!(arrivals.update(keys(&one, &again)), [NEEDS]);
    }
}
