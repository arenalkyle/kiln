//! The top bar: which buttons it shows and in what order.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TopItem {
    Search,
    Diff,
    Tickets,
    Todo,
    Ghosts,
    Mute,
    Settings,
}

pub const TOP_ITEMS: [(TopItem, &str, &str); 7] = [
    (TopItem::Search, "search", "Search"),
    (TopItem::Diff, "diff", "Diff"),
    (TopItem::Tickets, "tickets", "Tickets"),
    (TopItem::Todo, "todo", "Todo"),
    (TopItem::Ghosts, "ghosts", "Ghosts"),
    (TopItem::Mute, "mute", "Mute"),
    (TopItem::Settings, "settings", "Settings"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Moving,
    Still,
}

pub fn name_of(_item: TopItem) -> &'static str {
    ""
}

pub fn ordered(_saved: &[String]) -> Vec<TopItem> {
    Vec::new()
}

pub fn moved(_order: &[TopItem], _item: TopItem, _to: usize) -> Vec<TopItem> {
    Vec::new()
}

pub fn shown(_order: &[TopItem], _hidden: &[String], _tickets: bool) -> Vec<TopItem> {
    Vec::new()
}

pub fn drag_started(_dx: f32) -> bool {
    false
}

pub fn ghosts_mark(_running: usize, _reduce_motion: bool) -> Option<Mark> {
    None
}

#[cfg(test)]
mod tests {
    use super::TopItem::{Diff, Ghosts, Mute, Search, Settings, Tickets, Todo};
    use super::*;

    const DEFAULT: [TopItem; 7] = [Search, Diff, Tickets, Todo, Ghosts, Mute, Settings];

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_unknown_name_is_ignored_and_a_new_button_takes_its_default_place() {
        let saved = names(&[
            "ghosts", "search", "diff", "bogus", "todo", "mute", "settings",
        ]);
        assert_eq!(
            ordered(&saved),
            [Ghosts, Search, Diff, Tickets, Todo, Mute, Settings]
        );
        assert_eq!(ordered(&[]), DEFAULT);
    }

    #[test]
    fn a_moved_button_lands_at_its_new_place() {
        assert_eq!(
            moved(&DEFAULT, Ghosts, 0),
            [Ghosts, Search, Diff, Tickets, Todo, Mute, Settings]
        );
        assert_eq!(
            moved(&DEFAULT, Search, 99),
            [Diff, Tickets, Todo, Ghosts, Mute, Settings, Search]
        );
    }

    #[test]
    fn settings_is_never_hidden_and_tickets_show_only_while_on() {
        assert_eq!(
            shown(&DEFAULT, &names(&["todo", "settings"]), false),
            [Search, Diff, Ghosts, Mute, Settings]
        );
    }

    #[test]
    fn a_drag_starts_only_past_4_px() {
        assert!(!drag_started(4.0));
        assert!(drag_started(4.5));
        assert!(drag_started(-4.5));
    }

    #[test]
    fn the_mark_moves_only_while_ghosts_work() {
        assert_eq!(ghosts_mark(0, false), None);
        assert_eq!(ghosts_mark(1, false), Some(Mark::Moving));
        assert_eq!(ghosts_mark(2, true), Some(Mark::Still));
    }
}
