//! The cards panel's view model (pure, no GPUI): which cards show and in what order, how a body
//! is condensed, and what a card says about itself. The card component and the 8.2 Ticker
//! render [`CardView`]s built here.

use std::collections::BTreeSet;

use kiln_core::cards::{Card, CardKind, CardOption, DECISION_META};
use kiln_core::drift::short_id;
use kiln_core::review::deliver::{Delivery, DeliveryStatus, Verdict};
use kiln_core::scripts::card::{self as script, Step};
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

/// What the card panel shows: the views a status bar chip or the Catch up button can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanelTarget {
    /// Sessions at a permission prompt or a question.
    NeedsYou,
    Cards(CardFilter),
    /// Tickets that wait on you.
    Tickets,
    /// "Since you last looked".
    #[default]
    CatchUp,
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
}

impl PanelState {
    pub fn toggle_expanded(&mut self, id: &str) {
        if !self.expanded.remove(id) {
            self.expanded.insert(id.to_owned());
        }
    }

    /// Closes the expansion of `id`; false when it was not expanded.
    pub fn collapse(&mut self, id: &str) -> bool {
        self.expanded.remove(id)
    }
}

/// The cards to list: open ones before resolved ones (when shown), Decisions before Infos, newest
/// first. `open_ticket` is the Ticket open in the sidebar, used by `ticket_only`.
pub fn visible<'a>(
    cards: &'a [Card],
    state: &PanelState,
    open_ticket: Option<&str>,
) -> Vec<&'a Card> {
    let mut out: Vec<&Card> = cards
        .iter()
        .filter(|c| c.is_open() || state.show_resolved)
        .filter(|c| state.filter.admits(c.kind))
        .filter(|c| match (state.ticket_only, open_ticket) {
            (true, Some(t)) => c
                .ticket
                .as_deref()
                .is_some_and(|x| x.eq_ignore_ascii_case(t)),
            _ => true,
        })
        .collect();
    let rank = |c: &Card| (!c.is_open(), c.kind != CardKind::Decision);
    out.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.created.cmp(&a.created))
            .then_with(|| b.id.cmp(&a.id))
    });
    out
}

/// Open cards by kind, as `(decisions, infos)`.
pub fn open_counts(cards: &[Card]) -> (usize, usize) {
    let open = cards.iter().filter(|c| c.is_open());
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

/// "kiln-3 / Session 0000aaaaaaaa / 5m ago": the Ticket or External ID when known, the Session's
/// short ID when it has one, and the age.
pub fn source_line(card: &Card, now: OffsetDateTime) -> String {
    let mut parts = Vec::new();
    if let Some(t) = &card.ticket {
        parts.push(t.clone());
    }
    if let Some(s) = &card.session {
        parts.push(format!("Session {}", short_id(s.as_str())));
    }
    parts.push(relative_time(card.created, now));
    parts.join(" \u{b7} ")
}

/// Gives the view the number of the Session's terminal, when it is still open. The number's
/// button then stands for the Session, so the source line drops its ID.
pub fn with_session(
    mut view: CardView,
    card: &Card,
    open: Option<(u32, TerminalId)>,
    now: OffsetDateTime,
) -> CardView {
    if open.is_some() {
        let mut bare = card.clone();
        bare.session = None;
        view.source = source_line(&bare, now);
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

/// Everything a card component draws.
#[derive(Debug, Clone, PartialEq)]
pub struct CardView {
    pub id: String,
    pub kind: CardKind,
    pub title: String,
    pub source: String,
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
    /// Where an accepted review finding is on its way to the agent.
    pub delivery: Option<DeliveryView>,
    /// The command an open Script card asks to save, shown whole.
    pub script: Option<ScriptView>,
    /// The number and terminal of the card's Session, while its terminal is open.
    pub terminal: Option<(u32, TerminalId)>,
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
/// [`DECISION_LINES`]; an expanded card shows its whole body.
pub fn card_view(card: &Card, expanded: bool, now: OffsetDateTime) -> CardView {
    let (lines, chars) = match card.kind {
        CardKind::Info => (INFO_LINES, INFO_CHARS),
        CardKind::Decision => (DECISION_LINES, DECISION_CHARS),
    };
    let short = condense(&card.body_md, lines, chars);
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
    CardView {
        terminal: None,
        id: card.id.clone(),
        kind: card.kind,
        title: card.title.clone(),
        source: source_line(card, now),
        facts: card
            .meta
            .get("facts")
            .and_then(|f| f.as_str())
            .map(str::to_owned),
        body,
        expandable,
        expanded: show_full,
        options: if card.is_open() {
            card.options
                .iter()
                .filter(|o| !(is_script && o.key == script::SAVE))
                .cloned()
                .collect()
        } else {
            Vec::new()
        },
        // No Enter shortcut on a Script card: saving takes a deliberate click.
        primary: primary_option(card)
            .filter(|_| card.is_open() && !is_script)
            .map(|o| o.key.clone()),
        // An agent card's keys are bare numbers: show the answer instead.
        resolved: card.resolved.as_ref().map(|r| {
            card.options
                .iter()
                .find(|o| o.key == r.option_key && card.meta["type"] == DECISION_META)
                .map_or_else(|| r.option_key.clone(), |o| o.label.clone())
        }),
        can_open: card.session.is_some() || card.ticket.is_some(),
        delivery: None,
        script: is_script.then_some(ScriptView::Loading),
    }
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
    fn order_is_open_before_resolved_decisions_before_info_newest_first() {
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
        assert_eq!(ids(&state), ["d2", "d1", "i2", "i1"], "resolved hidden");
        state.show_resolved = true;
        assert_eq!(ids(&state), ["d2", "d1", "i2", "i1", "d3"]);
        state.filter = CardFilter::Info;
        assert_eq!(ids(&state), ["i2", "i1"]);
        state.filter = CardFilter::Decisions;
        assert_eq!(ids(&state), ["d2", "d1", "d3"]);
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
            ["c", "b", "a"],
            "no open Ticket, no filter"
        );
        state.ticket_only = false;
        assert_eq!(ids(Some("kiln-2"), &state), ["c", "b", "a"]);
        assert_eq!(open_counts(&cards), (1, 2));
    }

    #[test]
    fn source_line_names_ticket_session_and_age() {
        let mut c = card(CardKind::Info, "x", 0, Some("kiln-3"));
        c.session = Some(SessionId::parse("0000aaaaaaaa00000001").unwrap());
        assert_eq!(
            source_line(&c, at(5 * 60 + 3)),
            "kiln-3 \u{b7} Session 0000aaaaaaaa \u{b7} 5m ago"
        );
        c.ticket = None;
        c.session = None;
        assert_eq!(source_line(&c, at(10)), "just now");
        assert_eq!(relative_time(at(0), at(3 * 3600)), "3h ago");
        assert_eq!(relative_time(at(0), at(2 * 86_400)), "2d ago");
        assert_eq!(
            relative_time(at(50), at(0)),
            "just now",
            "a clock skew never goes negative"
        );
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
        assert_eq!(v.resolved.as_deref(), Some("keep"));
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
}
