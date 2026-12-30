use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Context, Empty, EventEmitter, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Render, Window, anchored, deferred, div,
    prelude::*, px,
};
use gpui_base::A11yDisabledExt as _;
use gpui_component::{ActiveTheme, Icon};
use kiln_core::settings::Settings;

use crate::motion::wipe_in;
use crate::session_bar::is_menu_key;
use crate::status_bar_model::{ITEMS, is_shown};
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::top_bar::{TOP_ITEMS, TopItem, name_of};

const MARK: f32 = 14.0;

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

pub fn entries(item: Option<BarItem>, top: bool, settings: &Settings) -> Vec<MenuEntry> {
    let mut out = item.map_or_else(Vec::new, |item| own(item, settings));
    if top {
        let hidden = &settings.top_bar.hidden;
        out.extend(TOP_ITEMS.iter().map(|&(item, name, label)| {
            let always = item == TopItem::Settings;
            let off = item == TopItem::Tickets && !settings.tickets_enabled;
            MenuEntry::Show {
                item: BarItem::Top(item),
                label,
                shown: always || (!off && !hidden.iter().any(|h| h == name)),
                locked: always || off,
            }
        }));
    } else {
        out.extend(ITEMS.iter().map(|&(name, label)| MenuEntry::Show {
            item: BarItem::Status(name),
            label,
            shown: is_shown(&settings.status_bar_hidden, name),
            locked: false,
        }));
    }
    out
}

fn own(item: BarItem, settings: &Settings) -> Vec<MenuEntry> {
    let open = |label, row| MenuEntry::Open { label, row };
    let toggle = |setting, label, on| MenuEntry::Toggle { setting, label, on };
    let notifications = toggle(
        Toggle::Notifications,
        "Desktop notifications",
        settings.notifications,
    );
    let panel_sides = open("Panel sides…", "panel_sides");
    let mut list = match item {
        BarItem::Top(TopItem::Search) => vec![open("Keyboard shortcuts…", "shortcuts")],
        BarItem::Top(TopItem::Diff | TopItem::Todo) => vec![panel_sides],
        BarItem::Top(TopItem::Tickets) => {
            vec![open("Ticket settings…", "tickets_enabled"), panel_sides]
        }
        BarItem::Top(TopItem::Ghosts) => vec![
            toggle(Toggle::Ghosts, "Ghosts on", settings.ghosts.on),
            open("Ghost settings…", "ghosts"),
        ],
        BarItem::Top(TopItem::Mute) => vec![
            toggle(Toggle::Sounds, "Sounds", settings.sounds),
            notifications,
            open("Sound settings…", "sounds"),
        ],
        BarItem::Top(TopItem::Settings) => Vec::new(),
        BarItem::Status("five_hour" | "seven_day" | "spend") => {
            vec![open("Accounts…", "accounts")]
        }
        BarItem::Status("cost_today" | "tokens") => {
            vec![open("Token settings…", "trim_output")]
        }
        BarItem::Status("model") => vec![open("Model settings…", "models")],
        BarItem::Status("context" | "cache") => {
            vec![open("Fresh Session suggestion…", "fresh_suggest_tokens")]
        }
        BarItem::Status("checks") => vec![open("Reviewer settings…", "reviewer_cli")],
        BarItem::Status("cards") => vec![toggle(
            Toggle::ResultCards,
            "Result cards",
            settings.result_cards,
        )],
        BarItem::Status("needs_you") => vec![
            notifications,
            open("Notification settings…", "notifications"),
        ],
        BarItem::Status(_) => Vec::new(),
    };
    match item {
        BarItem::Top(_) => list.push(open("Top bar settings…", "top_bar")),
        BarItem::Status("cards" | "needs_you") => {}
        BarItem::Status(_) => list.push(open("Status bar settings…", "status_bar_hidden")),
    }
    let fixed = matches!(
        item,
        BarItem::Top(TopItem::Settings) | BarItem::Status("cards" | "needs_you")
    );
    if !fixed {
        list.insert(0, MenuEntry::Hide(item));
    }
    list.push(MenuEntry::Separator);
    list
}

pub fn apply(entry: &MenuEntry, settings: &mut Settings) {
    let flip = |on: &mut bool| *on = !*on;
    match entry {
        MenuEntry::Hide(BarItem::Top(TopItem::Settings)) => {}
        MenuEntry::Hide(item) => set_hidden(*item, true, settings),
        MenuEntry::Show {
            item,
            shown,
            locked: false,
            ..
        } => set_hidden(*item, *shown, settings),
        MenuEntry::Toggle { setting, .. } => flip(match setting {
            Toggle::Ghosts => &mut settings.ghosts.on,
            Toggle::Notifications => &mut settings.notifications,
            Toggle::Sounds => &mut settings.sounds,
            Toggle::ResultCards => &mut settings.result_cards,
        }),
        MenuEntry::Show { .. } | MenuEntry::Open { .. } | MenuEntry::Separator => {}
    }
}

fn set_hidden(item: BarItem, hide: bool, settings: &mut Settings) {
    let (hidden, name) = hidden_list(item, settings);
    if !hide {
        hidden.retain(|h| h != name);
    } else if !hidden.iter().any(|h| h == name) {
        hidden.push(name.to_owned());
    }
}

fn hidden_list(item: BarItem, settings: &mut Settings) -> (&mut Vec<String>, &'static str) {
    match item {
        BarItem::Top(item) => (&mut settings.top_bar.hidden, name_of(item)),
        BarItem::Status(name) => (&mut settings.status_bar_hidden, name),
    }
}

pub(crate) fn on_menu<E: InteractiveElement>(
    element: E,
    open: impl Fn(Option<Point<Pixels>>, &mut Window, &mut App) + 'static,
) -> E {
    let open = Rc::new(open);
    let keyed = open.clone();
    element
        .capture_any_mouse_down(|ev, window, _| {
            if ev.button == MouseButton::Right {
                window.prevent_default();
            }
        })
        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            open(Some(ev.position), window, cx);
        })
        .on_key_down(move |ev, window, cx| {
            if is_menu_key(&ev.keystroke) {
                cx.stop_propagation();
                window.prevent_default();
                keyed(None, window, cx);
            }
        })
}

struct Shown {
    item: Option<BarItem>,
    top: bool,
    at: Point<Pixels>,
}

pub struct BarMenu {
    open: Option<Shown>,
    settings: Settings,
    frame: FocusHandle,
    rows: Vec<FocusHandle>,
    return_to: Option<FocusHandle>,
}

impl EventEmitter<MenuEntry> for BarMenu {}

fn takes_focus(entry: &MenuEntry) -> bool {
    !matches!(
        entry,
        MenuEntry::Separator | MenuEntry::Show { locked: true, .. }
    )
}

impl BarMenu {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open: None,
            settings: Settings::default(),
            frame: cx.focus_handle(),
            rows: Vec::new(),
            return_to: None,
        }
    }

    #[cfg(test)]
    pub fn item(&self) -> Option<Option<BarItem>> {
        self.open.as_ref().map(|o| o.item)
    }

    /// The lines of the open menu.
    #[cfg(test)]
    pub fn lines(&self) -> Vec<MenuEntry> {
        self.open
            .as_ref()
            .map_or_else(Vec::new, |o| entries(o.item, o.top, &self.settings))
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn sync(&mut self, settings: Settings) {
        self.settings = settings;
    }

    pub fn open(
        &mut self,
        item: Option<BarItem>,
        top: bool,
        at: Point<Pixels>,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.has_focus(window, cx) {
            self.return_to = window.focused(cx);
        }
        self.settings = settings;
        self.open = Some(Shown { item, top, at });
        let list = entries(item, top, &self.settings);
        self.rows = list.iter().map(|_| cx.focus_handle()).collect();
        if let Some(first) = list.iter().position(takes_focus) {
            window.focus(&self.rows[first], cx);
        }
        cx.notify();
    }

    fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.open.is_some()
            && (self.rows.iter().any(|f| f.is_focused(window))
                || self.frame.contains_focused(window, cx))
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.has_focus(window, cx);
        self.open = None;
        if let Some(back) = self.return_to.take().filter(|_| held) {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn choose(&mut self, entry: MenuEntry, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(entry, MenuEntry::Hide(_) | MenuEntry::Open { .. }) {
            self.close(window, cx);
        }
        cx.emit(entry);
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &self.open else { return };
        let down = match ev.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                self.close(window, cx);
                return;
            }
            "down" => true,
            "up" => false,
            _ => return,
        };
        let able: Vec<&FocusHandle> = entries(shown.item, shown.top, &self.settings)
            .iter()
            .zip(&self.rows)
            .filter(|(entry, _)| takes_focus(entry))
            .map(|(_, row)| row)
            .collect();
        if able.is_empty() {
            return;
        }
        let step = if down { 1 } else { able.len() - 1 };
        let next = able
            .iter()
            .position(|f| f.is_focused(window))
            .map_or(0, |at| (at + step) % able.len());
        cx.stop_propagation();
        window.focus(able[next], cx);
        cx.notify();
    }

    fn row(&self, at: usize, entry: MenuEntry, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (label, mark, locked) = match &entry {
            MenuEntry::Separator => {
                return div()
                    .flex_none()
                    .h(px(1.0))
                    .my(space::XS)
                    .bg(theme.border)
                    .into_any_element();
            }
            MenuEntry::Hide(_) => ("Hide", None, false),
            MenuEntry::Open { label, .. } => (*label, None, false),
            MenuEntry::Toggle { label, on, .. } => (*label, Some(*on), false),
            MenuEntry::Show {
                label,
                shown,
                locked,
                ..
            } => (*label, Some(*shown), *locked),
        };
        let role = if mark.is_some() {
            gpui::accesskit::Role::MenuItemCheckBox
        } else {
            gpui::accesskit::Role::MenuItem
        };
        let hover = theme.border;
        let row = div()
            .id(("bar-menu-row", at))
            .role(role)
            .aria_label(label)
            .when_some(mark, |d, on| {
                d.aria_toggled(if on {
                    gpui::accesskit::Toggled::True
                } else {
                    gpui::accesskit::Toggled::False
                })
            })
            .flex()
            .flex_none()
            .items_center()
            .gap(space::SM)
            .h(HIT_TARGET)
            .px(space::SM)
            .rounded(radius::SM)
            .border_1()
            .border_color(gpui::transparent_black())
            .whitespace_nowrap()
            .child(div().flex_none().w(px(MARK)).when(mark == Some(true), |d| {
                d.child(Icon::empty().path("icons/check.svg").size(px(MARK)))
            }))
            .child(label);
        if locked {
            return row
                .text_color(theme.muted_foreground)
                .a11y_disabled(true)
                .into_any_element();
        }
        row.track_focus(&self.rows[at])
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .focus(move |d| d.border_color(theme.ring))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.choose(entry.clone(), window, cx);
            }))
            .into_any_element()
    }
}

impl Render for BarMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(&Shown { item, top, at }) = self.open.as_ref() else {
            return Empty.into_any_element();
        };
        let theme = cx.theme().clone();
        let rows: Vec<AnyElement> = entries(item, top, &self.settings)
            .into_iter()
            .enumerate()
            .map(|(at, entry)| self.row(at, entry, cx))
            .collect();
        let popover = div()
            .id("bar-menu")
            .role(gpui::accesskit::Role::Menu)
            .track_focus(&self.frame)
            .occlude()
            .flex()
            .flex_col()
            .p(space::XS)
            .rounded(radius::MD)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(text::SMALL)
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .on_key_down(cx.listener(Self::key_down))
            .children(rows);
        let corner = if top {
            Anchor::TopLeft
        } else {
            Anchor::BottomLeft
        };
        deferred(
            anchored()
                .position(at)
                .anchor(corner)
                .snap_to_window()
                .child(wipe_in("bar-menu-wipe", popover)),
        )
        .with_priority(1)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_view::has_row;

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
                list.iter()
                    .any(|e| matches!(e, MenuEntry::Toggle { setting, .. } if *setting == toggle)),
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
