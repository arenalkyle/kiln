//! The Ticker's view model (pure, no GPUI): which items the strip shows and in what order.
//! Order: Sessions waiting on you, open Decision cards, running Sessions, open Info cards, usage.

use std::collections::HashMap;

use kiln_core::attention::SessionAttention;
use kiln_core::cards::{Card, CardKind};
use kiln_core::session::SessionRecord;
use kiln_core::terminal::TerminalId;
use kiln_core::time::OffsetDateTime;
use kiln_core::usage::UsageReport;

use crate::cards_model::{CardFilter, open_counts};
use crate::chips::Chip;

/// Marker before a "needs you" item. Plain ASCII: not every UI font has a warning sign.
pub const NEEDS_MARK: &str = "!";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    Working,
    /// Waiting on you (a permission prompt or a question).
    Waiting,
    Idle,
}

/// What a click on an item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickerAction {
    /// Select the Session's tab.
    Focus(TerminalId),
    /// Open the cards popover with this filter.
    OpenCards(CardFilter),
    None,
}

/// Item kinds in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TickerKind {
    NeedsYou,
    Decisions,
    Running,
    Info,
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
    /// Drawn highlighted for a moment (a new Decision arrived).
    pub emphasis: bool,
}

/// What the Ticker is built from.
pub struct TickerInput<'a> {
    /// The running Sessions of this process (see [`crate::chips::build`]), oldest first.
    pub chips: &'a [Chip],
    pub sessions: &'a [SessionRecord],
    pub attention: &'a HashMap<String, SessionAttention>,
    pub cards: &'a [Card],
    pub usage: &'a UsageReport,
    pub now: OffsetDateTime,
    /// A Decision card arrived a moment ago.
    pub flash_decisions: bool,
}

/// "45s", "12m", "1h 05m".
pub fn elapsed(secs: i64) -> String {
    let secs = secs.max(0);
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        _ => format!("{}h {:02}m", secs / 3600, secs % 3600 / 60),
    }
}

pub fn build(input: &TickerInput<'_>) -> Vec<TickerItem> {
    let mut items: Vec<TickerItem> = Vec::new();
    // Waiting Sessions replace their running item, longest wait first.
    let mut waiting: Vec<(&Chip, &SessionAttention)> = input
        .chips
        .iter()
        .filter_map(|c| Some((c, input.attention.get(&c.session)?)))
        .filter(|(_, a)| a.waiting.is_some())
        .collect();
    waiting.sort_by_key(|(_, a)| a.waiting.as_ref().map(|w| w.since));
    for (chip, a) in &waiting {
        let message = a.waiting.as_ref().map_or("", |w| w.message.as_str());
        let text = format!("{NEEDS_MARK} {} needs you: {message}", chip.label);
        items.push(TickerItem {
            id: format!("needs-{}", chip.session),
            kind: TickerKind::NeedsYou,
            text: text.trim_end_matches([':', ' ']).to_owned(),
            dot: Some(Dot::Waiting),
            action: TickerAction::Focus(chip.terminal),
            emphasis: false,
        });
    }

    let (decisions, infos) = open_counts(input.cards);
    if decisions > 0 {
        items.push(TickerItem {
            id: "decisions".into(),
            kind: TickerKind::Decisions,
            text: format!("{decisions} decisions"),
            dot: None,
            action: TickerAction::OpenCards(CardFilter::Decisions),
            emphasis: input.flash_decisions,
        });
    }

    for chip in input.chips {
        let a = input.attention.get(&chip.session);
        if a.is_some_and(|a| a.waiting.is_some()) {
            continue;
        }
        let mut text = chip.label.clone();
        if let Some(s) = input.sessions.iter().find(|s| s.id == chip.session) {
            text.push(' ');
            text.push_str(&elapsed((input.now - s.started_at).whole_seconds()));
        }
        if let Some(tool) = a.and_then(|a| a.last_tool.as_deref()) {
            text.push_str(" \u{b7} ");
            text.push_str(tool);
        }
        if let Some(n) = a.map(|a| a.blocked_calls).filter(|n| *n > 0) {
            text.push_str(&format!(" \u{b7} {n} blocked"));
        }
        items.push(TickerItem {
            id: format!("session-{}", chip.session),
            kind: TickerKind::Running,
            text,
            dot: Some(if a.is_none_or(|a| a.idle) {
                Dot::Idle
            } else {
                Dot::Working
            }),
            action: TickerAction::Focus(chip.terminal),
            emphasis: false,
        });
    }

    if infos > 0 {
        items.push(TickerItem {
            id: "info".into(),
            kind: TickerKind::Info,
            text: format!("{infos} info"),
            dot: None,
            action: TickerAction::OpenCards(CardFilter::Info),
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
    // Stable: the kinds are already pushed in order except Decisions, which precede Running.
    items.sort_by_key(|i| i.kind);
    items
}

/// The Decision cards that are open, by ID (what "a new Decision arrived" compares).
pub fn open_decision_ids(cards: &[Card]) -> Vec<String> {
    cards
        .iter()
        .filter(|c| c.is_open() && c.kind == CardKind::Decision)
        .map(|c| c.id.clone())
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use kiln_core::attention::{WaitKind, Waiting};
    use kiln_core::cards::Resolution;
    use kiln_core::session::{Binding, SessionState};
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
            binding: Binding::Ticket(label.into()),
            label: label.into(),
            title: String::new(),
            state: SessionState::Running,
            repo: None,
            worktree: None,
            branch: None,
            shared: false,
        }
    }

    fn record(id: &str, started: i64) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            state: SessionState::Running,
            binding: Binding::Scratch,
            workspace: "ws".into(),
            cwd: "/w".into(),
            agent: "claude".into(),
            branch: None,
            terminal: None,
            pid: None,
            started_at: at(started),
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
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

    #[test]
    fn items_come_in_the_decided_order() {
        let chips = [
            chip("s1", "kiln-1", 1),
            chip("s2", "UX-12", 2),
            chip("s3", "Scratch", 3),
        ];
        let sessions = [record("s1", 0), record("s2", 100), record("s3", 200)];
        let attention = HashMap::from([
            (
                "s1".to_owned(),
                SessionAttention {
                    idle: false,
                    last_tool: Some("Edit b.txt".into()),
                    ..SessionAttention::default()
                },
            ),
            (
                "s2".to_owned(),
                waiting(50, "Claude needs your permission to use Bash"),
            ),
            (
                "s3".to_owned(),
                waiting(10, "Claude is waiting for your input"),
            ),
        ]);
        let cards = [
            card("d1", CardKind::Decision, false),
            card("i1", CardKind::Info, false),
            card("i2", CardKind::Info, false),
            card("d2", CardKind::Decision, true),
        ];
        let usage = usage(12_300, 4_000_000);
        let items = build(&TickerInput {
            chips: &chips,
            sessions: &sessions,
            attention: &attention,
            cards: &cards,
            usage: &usage,
            now: at(400),
            flash_decisions: true,
        });
        let got: Vec<(TickerKind, &str)> =
            items.iter().map(|i| (i.kind, i.text.as_str())).collect();
        assert_eq!(
            got,
            [
                // Longest wait first; a waiting Session has no running item.
                (
                    TickerKind::NeedsYou,
                    "! Scratch needs you: Claude is waiting for your input"
                ),
                (
                    TickerKind::NeedsYou,
                    "! UX-12 needs you: Claude needs your permission to use Bash"
                ),
                (TickerKind::Decisions, "1 decisions"),
                (TickerKind::Running, "kiln-1 6m \u{b7} Edit b.txt"),
                (TickerKind::Info, "2 info"),
                (TickerKind::Usage, "5h: 12k \u{b7} 7d: 4M"),
            ]
        );
        assert!(items[2].emphasis);
        assert_eq!(items[0].dot, Some(Dot::Waiting));
        assert_eq!(items[3].dot, Some(Dot::Working));
        assert_eq!(items[0].action, TickerAction::Focus(TerminalId(3)));
        assert_eq!(
            items[2].action,
            TickerAction::OpenCards(CardFilter::Decisions)
        );
        assert_eq!(items[4].action, TickerAction::OpenCards(CardFilter::Info));
        assert_eq!(items[5].action, TickerAction::None);
    }

    #[test]
    fn empty_things_make_no_items_and_idle_sessions_show_idle() {
        let none = build(&TickerInput {
            chips: &[],
            sessions: &[],
            attention: &HashMap::new(),
            cards: &[card("d", CardKind::Decision, true)],
            usage: &UsageReport::default(),
            now: at(0),
            flash_decisions: false,
        });
        assert!(none.is_empty());
        let chips = [chip("s1", "kiln-1", 1)];
        let attention = HashMap::from([(
            "s1".to_owned(),
            SessionAttention {
                blocked_calls: 2,
                ..SessionAttention::default()
            },
        )]);
        let items = build(&TickerInput {
            chips: &chips,
            sessions: &[record("s1", 0)],
            attention: &attention,
            cards: &[],
            usage: &UsageReport::default(),
            now: at(3725),
            flash_decisions: false,
        });
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text, "kiln-1 1h 02m \u{b7} 2 blocked");
        assert_eq!(items[0].dot, Some(Dot::Idle));
        // A Session the log has not been read for yet is idle, with no tool.
        let items = build(&TickerInput {
            chips: &chips,
            sessions: &[],
            attention: &HashMap::new(),
            cards: &[],
            usage: &UsageReport::default(),
            now: at(5),
            flash_decisions: false,
        });
        assert_eq!(items[0].text, "kiln-1");
    }

    #[test]
    fn elapsed_reads_compactly() {
        assert_eq!(elapsed(-3), "0s");
        assert_eq!(elapsed(59), "59s");
        assert_eq!(elapsed(60), "1m");
        assert_eq!(elapsed(3599), "59m");
        assert_eq!(elapsed(3600), "1h 00m");
        assert_eq!(elapsed(7500), "2h 05m");
    }

    #[test]
    fn open_decisions_are_listed_by_id() {
        let cards = [
            card("a", CardKind::Decision, false),
            card("b", CardKind::Info, false),
            card("c", CardKind::Decision, true),
            card("d", CardKind::Decision, false),
        ];
        assert_eq!(open_decision_ids(&cards), ["a", "d"]);
    }
}
