use std::collections::HashMap;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, InteractiveElement, Pixels, Point, Window, div,
    prelude::*, px,
};
use gpui_component::ActiveTheme;

use super::layout::measure;
use super::{CARDS, STRIP, Ticker};
use crate::bar_menu::{BarItem, BarMenu, MenuEntry, on_menu};
use crate::status_bar_model::ITEMS;
use crate::terminal_area::AreaEvent;
use crate::ticker_model::TickerAction;
use crate::tokens::radius;

pub(super) struct State {
    pub(super) bar: Entity<BarMenu>,
    item_focus: HashMap<&'static str, FocusHandle>,
}

impl State {
    pub(super) fn new(cx: &mut Context<Ticker>) -> Self {
        let bar = cx.new(BarMenu::new);
        cx.observe(&bar, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&bar, |this, _, entry: &MenuEntry, cx| {
            let entry = entry.clone();
            this.area
                .update(cx, |_, cx| cx.emit(AreaEvent::BarChoice(entry)));
        })
        .detach();
        Self {
            bar,
            item_focus: ITEMS
                .iter()
                .map(|&(name, _)| (name, cx.focus_handle().tab_index(0).tab_stop(true)))
                .collect(),
        }
    }
}

impl Ticker {
    pub(super) fn with_bar_menu<E: InteractiveElement>(
        &self,
        strip: E,
        cx: &mut Context<Self>,
    ) -> E {
        let strip = self.with_menu(strip, None, STRIP, cx);
        if let Some(settings) = self.area.read(cx).shown_settings() {
            self.menu.bar.update(cx, |menu, _| menu.sync(settings));
        }
        strip
    }

    /// What an item's action opens.
    pub fn perform(&mut self, action: TickerAction, cx: &mut Context<Self>) {
        let TickerAction::Open(target) = action;
        self.cards_panel
            .update(cx, |p, pcx| p.show(target, Some(CARDS), pcx));
    }

    pub(super) fn with_menu<E: InteractiveElement>(
        &self,
        element: E,
        item: Option<&'static str>,
        key: &'static str,
        cx: &Context<Self>,
    ) -> E {
        let view = cx.weak_entity();
        on_menu(element, move |at, window, cx| {
            let _ = view.update(cx, |this, cx| this.open_menu(item, key, at, window, cx));
        })
    }

    pub(super) fn open_menu(
        &mut self,
        item: Option<&'static str>,
        key: &str,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.area.read(cx).shown_settings() else {
            return;
        };
        let at = at.unwrap_or_else(|| {
            self.bounds
                .borrow()
                .get(key)
                .map(|b| b.origin)
                .unwrap_or_default()
        });
        self.menu.bar.update(cx, |menu, cx| {
            menu.open(item.map(BarItem::Status), false, at, settings, window, cx);
        });
    }

    pub(super) fn render_item(
        &self,
        name: &'static str,
        figure: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ring = cx.theme().ring;
        let item = div()
            .id(name)
            .relative()
            .flex_none()
            .m(px(-1.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .rounded(radius::MD)
            .track_focus(&self.menu.item_focus[name])
            .focus_visible(move |d| d.border_color(ring))
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(figure)
            .child(measure(&self.bounds, name.into()));
        self.with_menu(item, Some(name), name, cx)
            .into_any_element()
    }
}
