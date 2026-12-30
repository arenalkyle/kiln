use kiln_core::cards::{Card, CardKind, counts};
use kiln_core::pr_card::Seen;
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

    pub(super) fn admits(self, kind: CardKind) -> bool {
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
    /// The unseen warnings, errors and limits.
    Inbox,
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::cards_model::tests::{at, card};
    use crate::cards_model::{CardFilter, PanelState, hold_order, open_counts, visible};
    use kiln_core::cards::{CardKind, CardOption, Resolution};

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
}
