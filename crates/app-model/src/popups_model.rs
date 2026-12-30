//! The stack of pop-ups at the bottom right: which show, how long each stays, and what waits.

use std::time::{Duration, Instant};

/// Pop-ups on screen at once; the rest wait for a free place.
pub const SHOWN: usize = 3;
/// How long a pop-up stays after it first shows.
pub const STAYS: Duration = Duration::from_secs(5);

/// What a pop-up is about, for its mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupKind {
    Warning,
    Error,
    Limit,
    /// A plain result: not kept in the inbox.
    Plain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Popup {
    /// The inbox entry's ID; a plain result has its own.
    pub key: String,
    pub kind: PopupKind,
    pub text: String,
    /// A warning's words, for its menu (none of them: the same-file warning); `None` for
    /// everything else, which has no menu.
    pub words: Option<Vec<String>>,
}

/// Time left to the pop-ups, oldest first.
#[derive(Debug, Default)]
pub struct Queue {
    items: Vec<(Popup, Duration)>,
    /// When the time left was last reckoned.
    at: Option<Instant>,
    /// The pointer is over a pop-up.
    pub hovered: bool,
    /// The menu of a pop-up is open.
    pub menu: bool,
    /// No window draws the pop-ups.
    pub covered: bool,
}

impl Queue {
    /// Takes the time since the last call from the shown ones, unless time stands. True when one
    /// left.
    pub fn advance(&mut self, now: Instant) -> bool {
        let passed = self
            .at
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at));
        self.at = Some(now);
        if self.hovered || self.menu || self.covered {
            return false;
        }
        for (_, left) in self.items.iter_mut().take(SHOWN) {
            *left = left.saturating_sub(passed);
        }
        let before = self.items.len();
        self.items.retain(|(_, left)| !left.is_zero());
        self.settle();
        before != self.items.len()
    }

    /// Adds `popup` as the newest. One with the same key stays where it is.
    pub fn push(&mut self, popup: Popup, now: Instant) {
        self.advance(now);
        match self.items.iter_mut().find(|(p, _)| p.key == popup.key) {
            Some((p, _)) => *p = popup,
            None => self.items.push((popup, STAYS)),
        }
    }

    pub fn remove(&mut self, key: &str, now: Instant) {
        self.advance(now);
        self.items.retain(|(p, _)| p.key != key);
        self.settle();
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.settle();
    }

    /// The pointer cannot leave a stack that is gone.
    fn settle(&mut self) {
        if self.items.is_empty() {
            self.hovered = false;
            self.menu = false;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The ones on screen, oldest (the lowest) first.
    pub fn shown(&self) -> impl DoubleEndedIterator<Item = &Popup> {
        self.items.iter().take(SHOWN).map(|(p, _)| p)
    }

    /// How many wait for a place.
    pub fn waiting(&self) -> usize {
        self.items.len().saturating_sub(SHOWN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn popup(key: &str) -> Popup {
        Popup {
            key: key.into(),
            kind: PopupKind::Plain,
            text: key.into(),
            words: None,
        }
    }

    fn keys(queue: &Queue) -> Vec<&str> {
        queue.shown().map(|p| p.key.as_str()).collect()
    }

    #[test]
    fn the_oldest_three_show_and_one_that_waited_has_its_full_time() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut queue = Queue::default();
        for key in ["1", "2", "3", "4"] {
            queue.push(popup(key), start);
        }
        assert_eq!(keys(&queue), ["1", "2", "3"]);
        assert_eq!(queue.waiting(), 1);
        assert!(!queue.advance(at(4900)));
        assert!(queue.advance(at(5000)));
        assert_eq!(keys(&queue), ["4"]);
        assert!(!queue.advance(at(9900)));
        assert!(queue.advance(at(10_000)));
        assert!(queue.is_empty());
    }

    #[test]
    fn time_stands_under_the_pointer_and_with_a_menu_open() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut queue = Queue::default();
        queue.push(popup("1"), start);
        queue.hovered = true;
        queue.advance(at(6));
        queue.hovered = false;
        queue.menu = true;
        queue.advance(at(12));
        queue.menu = false;
        assert!(!queue.advance(at(16)));
        assert!(queue.advance(at(17)));
    }
}
