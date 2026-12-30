use gpui::{
    Bounds, ClickEvent, Context, Div, InteractiveElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Subscription, Window, div, prelude::*, px,
};
use gpui_component::ActiveTheme;

use crate::app::AppView;
use crate::bar_menu::{BarItem, on_menu};
use crate::ghosts_model::working_tip;
use crate::panel_sides::{Columns, Panel};
use crate::tokens::{radius, space};
use crate::toolbar::{ToolbarButton, separator};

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

pub fn name_of(item: TopItem) -> &'static str {
    TOP_ITEMS[item as usize].1
}

pub fn label_of(item: TopItem) -> &'static str {
    TOP_ITEMS[item as usize].2
}

pub fn ordered(saved: &[String]) -> Vec<TopItem> {
    let mut order = Vec::new();
    for name in saved {
        if let Some(&(item, ..)) = TOP_ITEMS.iter().find(|(_, n, _)| n == name)
            && !order.contains(&item)
        {
            order.push(item);
        }
    }
    for (at, &(item, ..)) in TOP_ITEMS.iter().enumerate() {
        if order.contains(&item) {
            continue;
        }
        let before = TOP_ITEMS[..at]
            .iter()
            .rev()
            .find_map(|(earlier, ..)| order.iter().position(|i| i == earlier));
        order.insert(before.map_or(0, |i| i + 1), item);
    }
    order
}

pub fn moved(order: &[TopItem], item: TopItem, to: usize) -> Vec<TopItem> {
    let mut out: Vec<TopItem> = order.iter().copied().filter(|i| *i != item).collect();
    out.insert(to.min(out.len()), item);
    out
}

pub fn shown(order: &[TopItem], hidden: &[String], tickets: bool) -> Vec<TopItem> {
    order
        .iter()
        .copied()
        .filter(|&item| {
            (item == TopItem::Settings || !hidden.iter().any(|h| h == name_of(item)))
                && (tickets || item != TopItem::Tickets)
        })
        .collect()
}

pub fn drag_started(dx: f32) -> bool {
    dx.abs() > 4.0
}

pub fn ghosts_mark(running: usize, reduce_motion: bool) -> Option<Mark> {
    match (running, reduce_motion) {
        (0, _) => None,
        (_, true) => Some(Mark::Still),
        (_, false) => Some(Mark::Moving),
    }
}

pub fn saved_order(saved: &[String], order: &[TopItem]) -> Vec<String> {
    let known = |name: &String| TOP_ITEMS.iter().any(|(_, n, _)| n == name);
    let mut front = Vec::new();
    let mut after: Vec<(&str, &String)> = Vec::new();
    let mut last = None;
    for name in saved {
        match last {
            _ if known(name) => last = Some(name.as_str()),
            Some(last) => after.push((last, name)),
            None => front.push(name.clone()),
        }
    }
    for &item in order {
        let name = name_of(item);
        front.push(name.to_string());
        front.extend(
            after
                .iter()
                .filter(|(last, _)| *last == name)
                .map(|(_, unknown)| (*unknown).clone()),
        );
    }
    front
}

pub struct Drag {
    item: TopItem,
    from: f32,
    last: f32,
    started: bool,
    cancelled: bool,
    before: Vec<TopItem>,
    order: Vec<TopItem>,
    escape: Option<Subscription>,
}

impl AppView {
    fn top_order(&self) -> Vec<TopItem> {
        match &self.top_drag {
            Some(drag) if drag.started => drag.order.clone(),
            _ => ordered(&self.settings.top_bar.order),
        }
    }

    pub(crate) fn top_shown(&self) -> Vec<TopItem> {
        shown(
            &self.top_order(),
            &self.settings.top_bar.hidden,
            self.settings.tickets_enabled,
        )
    }

    fn top_press(&mut self, item: TopItem, x: f32) {
        let order = ordered(&self.settings.top_bar.order);
        self.top_drag = Some(Drag {
            item,
            from: x,
            last: x,
            started: false,
            cancelled: false,
            before: order.clone(),
            order,
            escape: None,
        });
    }

    pub(crate) fn top_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        over: Option<TopItem>,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &mut self.top_drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.top_drag = None;
            cx.notify();
            return;
        }
        let x = ev.position.x.as_f32();
        let step = x - drag.last;
        drag.last = x;
        if !drag.started {
            if !drag_started(x - drag.from) {
                return;
            }
            drag.started = true;
            let view = cx.weak_entity();
            drag.escape = Some(cx.intercept_keystrokes(move |event, _, cx| {
                if event.keystroke.key == "escape" {
                    view.update(cx, |this, cx| this.top_cancel(cx)).ok();
                }
            }));
            cx.notify();
        }
        let Some(over) = over.filter(|_| !drag.cancelled) else {
            return;
        };
        let at = |item| drag.order.iter().position(|i| *i == item);
        let (Some(from), Some(to)) = (at(drag.item), at(over)) else {
            return;
        };
        if (to > from && step > 0.0) || (to < from && step < 0.0) {
            drag.order = moved(&drag.order, drag.item, to);
            cx.notify();
        }
    }

    pub(crate) fn top_abandon(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = &mut self.top_drag {
            if drag.started {
                drag.cancelled = true;
                drag.order.clone_from(&drag.before);
                drag.escape = None;
            } else {
                self.top_drag = None;
            }
            cx.notify();
        }
    }

    pub(crate) fn top_release_outside(
        &mut self,
        ev: &MouseUpEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let inside = Bounds::new(Point::default(), window.viewport_size());
        if self.top_drag.is_some() && !inside.contains(&ev.position) {
            self.top_drag = None;
            cx.notify();
        }
    }

    fn top_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = &mut self.top_drag
            && drag.started
            && !drag.cancelled
        {
            drag.cancelled = true;
            drag.order.clone_from(&drag.before);
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(crate) fn top_release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.top_drag.take() else {
            return;
        };
        if drag.started && drag.order != drag.before {
            self.change_settings(
                move |s| s.top_bar.order = saved_order(&s.top_bar.order, &drag.order),
                window,
                cx,
            );
        }
        cx.notify();
    }

    fn top_click(
        &mut self,
        item: TopItem,
        ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match item {
            TopItem::Search => {
                if let Some(t) = &self.main_terminals {
                    let at = ev.position();
                    t.update(cx, |t, cx| t.press_search(at, window, cx));
                }
            }
            TopItem::Diff => self.toggle_diff_panel(cx),
            TopItem::Tickets => self.toggle_sidebar(cx),
            TopItem::Todo => {
                let open = !self.shown(Panel::Todo);
                self.set_todo_open(open, window, cx);
            }
            TopItem::Ghosts => {
                let open = !self.shown(Panel::Ghosts);
                self.set_ghosts_open(open, window, cx);
            }
            TopItem::Mute => self.toggle_mute(cx),
            TopItem::Settings => self.toggle_settings(window, cx),
        }
    }

    fn top_button(
        &self,
        item: TopItem,
        columns: &Columns,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> ToolbarButton {
        let button = |id, icon| ToolbarButton::new(id, icon, label_of(item)).compact(compact);
        let button = match item {
            TopItem::Search => button("toggle-search", "icons/search.svg").active(
                self.main_terminals
                    .as_ref()
                    .is_some_and(|t| t.read(cx).search().is_some()),
            ),
            TopItem::Diff => button("toggle-diff-panel", "icons/file-diff.svg")
                .active(columns.contains(Panel::Diff)),
            TopItem::Tickets => button("toggle-sidebar", "icons/ticket.svg")
                .active(columns.contains(Panel::Tickets)),
            TopItem::Todo => button("toggle-todo", "icons/list-todo.svg")
                .active(columns.contains(Panel::Todo))
                .count(
                    self.todo_panel
                        .as_ref()
                        .map_or(0, |p| p.read(cx).open_count()),
                ),
            TopItem::Ghosts => {
                let running = self
                    .terminals
                    .as_ref()
                    .map_or(0, |a| a.read(cx).ghosts().running);
                button("toggle-ghosts", crate::assets::GHOST_ICON)
                    .active(columns.contains(Panel::Ghosts))
                    .count(running)
                    .mark(ghosts_mark(running, cx.reduce_motion()))
                    .tip(working_tip(running))
            }
            TopItem::Mute => {
                let (icon, label) = if self.settings.muted {
                    ("icons/bell-off.svg", "Unmute")
                } else {
                    ("icons/bell.svg", "Mute sounds and notifications")
                };
                ToolbarButton::new("toggle-mute", icon, label)
                    .compact(true)
                    .crossfade()
            }
            TopItem::Settings => {
                ToolbarButton::new("open-settings", "icons/settings.svg", label_of(item))
                    .compact(true)
                    .active(columns.contains(Panel::Settings))
            }
        };
        button.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
            if !this.top_drag.as_ref().is_some_and(|d| d.started) {
                this.top_click(item, ev, window, cx);
            }
        }))
    }

    pub(crate) fn top_actions(
        &self,
        columns: &Columns,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let items = self.top_shown();
        let tail = items
            .iter()
            .rposition(|i| !matches!(i, TopItem::Mute | TopItem::Settings))
            .map_or(0, |i| i + 1);
        let mut actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(space::XS)
            .pr(space::SM)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(cx.listener(|this, ev, _, cx| this.top_drag_move(ev, None, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.top_release(window, cx)),
            );
        actions = self.with_top_menu(actions, None, cx);
        for (at, item) in items.into_iter().enumerate() {
            if at == tail {
                actions = actions.child(separator(cx));
            }
            let ring = cx.theme().ring;
            let slot = div()
                .id(("top-item", item as usize))
                .role(gpui::accesskit::Role::Group)
                .aria_label(label_of(item))
                .relative()
                .flex()
                .flex_none()
                .m(px(-1.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .rounded(radius::MD)
                .track_focus(&self.top_focus[item as usize])
                .focus_visible(move |d| d.border_color(ring))
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if ev.is_keyboard() {
                        this.top_click(item, ev, window, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                        this.top_press(item, ev.position.x.as_f32());
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev, _, cx| {
                    this.top_drag_move(ev, Some(item), cx);
                }))
                .child(self.top_button(item, columns, compact, cx))
                .child(self.top_probe(item));
            actions = actions.child(self.with_top_menu(slot, Some(item), cx));
        }
        actions
    }

    pub(crate) fn with_top_menu<E: InteractiveElement>(
        &self,
        element: E,
        item: Option<TopItem>,
        cx: &Context<Self>,
    ) -> E {
        let view = cx.weak_entity();
        on_menu(element, move |at, window, cx| {
            let _ = view.update(cx, |this, cx| this.open_top_menu(item, at, window, cx));
        })
    }

    fn open_top_menu(
        &mut self,
        item: Option<TopItem>,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = at.unwrap_or_else(|| {
            item.and_then(|item| self.top_bounds.borrow().get(&item).map(Bounds::bottom_left))
                .unwrap_or_default()
        });
        let settings = self.settings.clone();
        self.bar_menu.update(cx, |menu, cx| {
            menu.open(item.map(BarItem::Top), true, at, settings, window, cx);
        });
    }

    fn top_probe(&self, item: TopItem) -> impl IntoElement {
        let seen = self.top_bounds.clone();
        gpui::canvas(
            move |bounds, _, _| {
                seen.borrow_mut().insert(item, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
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
    fn an_unknown_name_is_saved_after_the_button_it_followed() {
        let saved = ["early", "search", "bogus", "other", "diff"].map(String::from);
        assert_eq!(
            saved_order(
                &saved,
                &[Diff, Search, Tickets, Todo, Ghosts, Mute, Settings]
            ),
            [
                "early", "diff", "search", "bogus", "other", "tickets", "todo", "ghosts", "mute",
                "settings"
            ]
        );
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
