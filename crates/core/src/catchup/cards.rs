//! The capped cards of the brief: one per theme, and past [`MAX_CARDS`] the least urgent themes
//! share the last one, so the cards still cover everything.

use time::{Duration, OffsetDateTime};

use super::{Brief, Fact, Theme, ThemeKind, urgency};

/// Most cards a brief shows.
pub const MAX_CARDS: usize = 7;

/// Start of the end-of-day window: the last 24 hours, whatever the time zone.
pub fn end_of_day_since(now: OffsetDateTime) -> OffsetDateTime {
    now - Duration::hours(24)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefCard {
    pub title: String,
    /// Ticket and External ticket IDs, sorted.
    pub tickets: Vec<String>,
    /// Most urgent first, then newest first.
    pub facts: Vec<Fact>,
}

fn title(t: &Theme) -> String {
    match t.kind {
        ThemeKind::Other => "Other".to_owned(),
        ThemeKind::Label | ThemeKind::Area | ThemeKind::Family => t.name.clone(),
    }
}

impl Brief {
    /// At most [`MAX_CARDS`] cards, in the themes' order.
    pub fn cards(&self) -> Vec<BriefCard> {
        let own = if self.themes.len() > MAX_CARDS {
            MAX_CARDS - 1
        } else {
            self.themes.len()
        };
        let (head, tail) = self.themes.split_at(own);
        let mut cards: Vec<BriefCard> = head
            .iter()
            .map(|t| BriefCard {
                title: title(t),
                tickets: t.tickets.clone(),
                facts: t.facts.clone(),
            })
            .collect();
        if !tail.is_empty() {
            let mut facts: Vec<Fact> = tail.iter().flat_map(|t| t.facts.clone()).collect();
            facts.sort_by_key(urgency);
            let mut tickets: Vec<String> = tail.iter().flat_map(|t| t.tickets.clone()).collect();
            tickets.sort();
            tickets.dedup();
            cards.push(BriefCard {
                title: "Everything else".to_owned(),
                tickets,
                facts,
            });
        }
        cards
    }
}
