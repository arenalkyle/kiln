use gpui::{Context, IntoElement, Render, Window, div};
use kiln_core::settings::Settings;

use crate::top_bar::TopItem;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarItem {
    Top(TopItem),
    Status(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Hide(BarItem),
    Toggle {
        setting: Toggle,
        label: &'static str,
        on: bool,
    },
    Open {
        label: &'static str,
        row: &'static str,
    },
    Separator,
    Show {
        item: BarItem,
        label: &'static str,
        shown: bool,
        locked: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Toggle {
    Ghosts,
    Notifications,
    Sounds,
    ResultCards,
}

pub fn entries(_item: Option<BarItem>, _top: bool, _settings: &Settings) -> Vec<MenuEntry> {
    Vec::new()
}

pub fn apply(_entry: &MenuEntry, _settings: &mut Settings) {}

pub struct BarMenu;

impl BarMenu {
    pub fn item(&self) -> Option<Option<BarItem>> {
        None
    }
}

impl Render for BarMenu {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_view::has_row;
    use crate::status_bar_model::ITEMS;
    use crate::top_bar::TOP_ITEMS;

    fn opens(list: &[MenuEntry], row: &str) -> bool {
        list.iter()
            .any(|e| matches!(e, MenuEntry::Open { row: r, .. } if *r == row))
    }

    fn shows(list: &[MenuEntry]) -> usize {
        list.iter()
            .filter(|e| matches!(e, MenuEntry::Show { .. }))
            .count()
    }

    fn rows_exist(list: &[MenuEntry]) {
        for entry in list {
            if let MenuEntry::Open { row, .. } = entry {
                assert!(has_row(row), "no row {row}");
            }
        }
    }

    fn hides(list: &[MenuEntry]) -> bool {
        list.iter().any(|e| matches!(e, MenuEntry::Hide(_)))
    }

    fn show_of(list: &[MenuEntry], wanted: BarItem) -> (bool, bool) {
        list.iter()
            .find_map(|e| match e {
                MenuEntry::Show {
                    item,
                    shown,
                    locked,
                    ..
                } if *item == wanted => Some((*shown, *locked)),
                _ => None,
            })
            .expect("a line for the item")
    }

    #[test]
    fn every_top_item_offers_hide_its_settings_and_the_list() {
        let settings = Settings::default();
        for (item, ..) in TOP_ITEMS {
            let list = entries(Some(BarItem::Top(item)), true, &settings);
            if item == TopItem::Settings {
                assert!(!hides(&list));
            } else {
                assert_eq!(list.first(), Some(&MenuEntry::Hide(BarItem::Top(item))));
            }
            assert!(opens(&list, "top_bar"), "{item:?}");
            assert_eq!(shows(&list), 7, "{item:?}");
            rows_exist(&list);
        }
    }

    #[test]
    fn every_status_item_offers_hide_its_settings_and_the_list() {
        let settings = Settings::default();
        for (name, _) in ITEMS {
            let list = entries(Some(BarItem::Status(name)), false, &settings);
            assert_eq!(list.first(), Some(&MenuEntry::Hide(BarItem::Status(name))));
            assert!(opens(&list, "status_bar_hidden"), "{name}");
            assert_eq!(shows(&list), 12, "{name}");
            rows_exist(&list);
        }
    }

    #[test]
    fn what_needs_the_user_and_the_card_button_cannot_be_hidden() {
        let settings = Settings::default();
        for (name, toggle) in [
            ("cards", Toggle::ResultCards),
            ("needs_you", Toggle::Notifications),
        ] {
            let list = entries(Some(BarItem::Status(name)), false, &settings);
            assert!(!hides(&list), "{name}");
            assert!(
                list.iter().any(
                    |e| matches!(e, MenuEntry::Toggle { setting, .. } if *setting == toggle)
                ),
                "{name}"
            );
            assert_eq!(shows(&list), 12, "{name}");
            rows_exist(&list);
        }
    }

    #[test]
    fn the_empty_bar_lists_every_item_with_its_mark() {
        let mut settings = Settings::default();
        settings.top_bar.hidden = vec!["todo".into()];
        let top = entries(None, true, &settings);
        assert_eq!((top.len(), shows(&top)), (7, 7));
        assert!(!show_of(&top, BarItem::Top(TopItem::Todo)).0);
        assert!(show_of(&top, BarItem::Top(TopItem::Settings)).1);
        let status = entries(None, false, &settings);
        assert_eq!((status.len(), shows(&status)), (12, 12));
    }

    #[test]
    fn choosing_a_hidden_item_brings_it_back() {
        let mut settings = Settings::default();
        settings.top_bar.hidden = vec!["diff".into()];
        let diff = BarItem::Top(TopItem::Diff);
        let show = entries(None, true, &settings)
            .into_iter()
            .find(|e| matches!(e, MenuEntry::Show { item, .. } if *item == diff))
            .expect("Diff's line");
        apply(&show, &mut settings);
        assert!(settings.top_bar.hidden.is_empty());
    }

    #[test]
    fn hiding_twice_writes_the_name_once() {
        let mut settings = Settings::default();
        let diff = MenuEntry::Hide(BarItem::Top(TopItem::Diff));
        apply(&diff, &mut settings);
        apply(&diff, &mut settings);
        assert_eq!(settings.top_bar.hidden, ["diff"]);
        apply(&MenuEntry::Hide(BarItem::Status("model")), &mut settings);
        assert_eq!(settings.status_bar_hidden, ["model"]);
    }
}
