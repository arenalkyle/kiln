//! The status bar (8.2, 19.1): a thin strip along the bottom of a window's terminal area with
//! chips for the Sessions that need you, open cards, Tickets awaiting you and usage, built by
//! [`crate::ticker_model`]. A chip grows the card panel out of itself; a chip with something new
//! pulses. The strip is absent while there is nothing to show. It scrolls horizontally when its
//! chips overflow (wheel, trackpad, drag); it never scrolls on its own.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Entity, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollHandle, SharedString, Window, canvas, div,
    point, prelude::*, px,
};
use gpui_component::ActiveTheme;

use crate::cards_panel::{CardsPanel, PANEL_WIDTH};
use crate::motion::{pulse, rubber_band, settle};
use crate::terminal_area::TerminalArea;
use crate::ticker_model::{self, Arrivals, TickerAction, TickerItem, TickerKind};
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::ui::{Pulses, paint_probe};

/// Height of the strip: a row of chips as tall as the hit target, and its border.
pub const STRIP_HEIGHT: f32 = 32.0;
/// Least room between the card panel and the ends of the strip.
const PANEL_MARGIN: f32 = 8.0;
/// A drag that moves further than this is a scroll, not a click.
const DRAG_SLOP: f32 = 4.0;

struct Drag {
    start_x: f32,
    start_offset: f32,
}

pub struct Ticker {
    area: Entity<TerminalArea>,
    cards_panel: Entity<CardsPanel>,
    scroll: ScrollHandle,
    drag: Option<Drag>,
    /// The last drag moved the strip: the click that ends it is not a click on an item.
    moved: bool,
    /// How far a drag is stretched past an end; springs back to 0 on release.
    over: f32,
    /// Where the strip and its chips were last painted, so the panel can grow out of one.
    bounds: Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    arrivals: Arrivals,
    pulses: Pulses,
}

/// The key of the strip itself in `bounds`.
const STRIP: &str = "strip";

/// Records where the parent, which must be `relative()`, was painted.
fn measure(
    bounds: &Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    key: SharedString,
) -> impl IntoElement {
    let bounds = bounds.clone();
    canvas(
        move |b, _, _| {
            bounds.borrow_mut().insert(key, b);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// How far from the strip's left edge a panel opened from a chip at `chip` starts: under its
/// left edge, pulled back so that it stays inside the strip.
fn panel_left(chip: f32, strip_left: f32, strip_width: f32) -> f32 {
    let most = (strip_width - PANEL_WIDTH - PANEL_MARGIN).max(PANEL_MARGIN);
    (chip - strip_left).clamp(PANEL_MARGIN, most)
}

impl Ticker {
    pub fn new(
        area: Entity<TerminalArea>,
        cards_panel: Entity<CardsPanel>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&area, |_, _, cx| cx.notify()).detach();
        Self {
            area,
            cards_panel,
            scroll: ScrollHandle::new(),
            drag: None,
            moved: false,
            over: 0.0,
            bounds: Rc::default(),
            arrivals: Arrivals::default(),
            pulses: Pulses::default(),
        }
    }

    /// Where the panel grown from chip `id` starts, from the strip's left edge.
    pub fn anchor(&self, id: &str) -> Option<f32> {
        let bounds = self.bounds.borrow();
        let (chip, strip) = (bounds.get(id)?, bounds.get(STRIP)?);
        Some(panel_left(
            chip.left().as_f32(),
            strip.left().as_f32(),
            strip.size.width.as_f32(),
        ))
    }

    /// The items the strip shows now.
    pub fn items(&self, cx: &gpui::App) -> Vec<TickerItem> {
        self.area.read(cx).ticker_items()
    }

    /// What a chip's action opens.
    pub fn perform(&mut self, action: TickerAction, cx: &mut Context<Self>) {
        if let TickerAction::Open(target) = action {
            let origin = self
                .items(cx)
                .into_iter()
                .find(|i| i.action == action)
                .and_then(|i| chip_id(i.kind));
            self.cards_panel
                .update(cx, |p, pcx| p.show(target, origin, pcx));
        }
    }

    /// A click on a chip: the panel grows out of it, or collapses back into it.
    fn click(
        &mut self,
        kind: TickerKind,
        action: TickerAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let TickerAction::Open(target) = action {
            self.cards_panel
                .update(cx, |p, pcx| p.toggle(target, chip_id(kind), window, pcx));
        }
    }

    fn drag_to(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(d) = &self.drag else { return };
        let dx = x - d.start_x;
        if dx.abs() > DRAG_SLOP {
            self.moved = true;
        }
        let max = self.scroll.max_offset().x.as_f32().abs();
        let wanted = d.start_offset + dx;
        let target = wanted.clamp(-max, 0.0);
        let width = self.scroll.bounds().size.width.as_f32();
        self.over = rubber_band(wanted - target, width.min(96.0));
        self.scroll.set_offset(point(px(target), px(0.0)));
        cx.notify();
    }

    fn drag_end(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        if self.over != 0.0 {
            self.over = 0.0;
            cx.notify();
        }
    }

    fn render_item(&self, item: &TickerItem, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let clickable = item.action != TickerAction::None;
        let (kind, action) = (item.kind, item.action);
        let open = chip_id(kind).is_some_and(|id| {
            let panel = self.cards_panel.read(cx);
            panel.is_open(cx) && panel.origin() == Some(id)
        });
        let id = SharedString::from(item.id.clone());
        let mut el = div()
            .id(SharedString::from(format!("ticker-{}", item.id)))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .gap(space::XS)
            .h(HIT_TARGET)
            .px(space::SM)
            .rounded(radius::MD)
            .whitespace_nowrap()
            .text_size(text::SMALL)
            // Usage only reports: it is not a chip to click.
            .when(clickable, |d| {
                d.border_1()
                    .border_color(if open || item.emphasis {
                        theme.primary
                    } else {
                        theme.border
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if !this.moved {
                            this.click(kind, action, window, cx);
                        }
                    }))
            })
            .when(item.emphasis, |d| {
                d.bg(theme.primary).text_color(theme.primary_foreground)
            })
            .when(clickable && !item.emphasis, |d| {
                let hover = theme.border;
                d.bg(theme.popover).hover(move |d| d.bg(hover))
            });
        if item.dot.is_some() {
            el = el.child(
                div()
                    .flex_none()
                    .size(space::SM)
                    .rounded_full()
                    .bg(theme.primary_foreground),
            );
        }
        if kind == TickerKind::Usage {
            el = el.text_color(theme.muted_foreground).ml_auto();
        }
        el.child(item.text.clone())
            .child(measure(&self.bounds, id))
            .children(pulse(
                "chip-pulse",
                self.pulses.count(&item.id),
                theme.primary,
            ))
            .into_any_element()
    }
}

/// The chip ID of the kinds that open the panel.
fn chip_id(kind: TickerKind) -> Option<&'static str> {
    match kind {
        TickerKind::NeedsYou => Some(ticker_model::NEEDS),
        TickerKind::Decisions => Some(ticker_model::DECISIONS),
        TickerKind::Info => Some(ticker_model::INFO),
        TickerKind::Tickets => Some(ticker_model::TICKETS),
        TickerKind::Usage => None,
    }
}

impl Render for Ticker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(keys) = self.area.read(cx).chip_keys() {
            for chip in self.arrivals.update(keys) {
                self.pulses.fire(chip);
            }
        }
        let items = self.items(cx);
        if items.is_empty() {
            return div().into_any_element();
        }
        let theme = cx.theme().clone();
        let over = settle("ticker-stretch", self.over, window, cx);
        let mut row = div()
            .id("ticker-scroll")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(space::SM)
            .px(space::SM)
            .relative()
            .left(px(over))
            .overflow_x_scroll()
            .track_scroll(&self.scroll)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, _| {
                    this.moved = false;
                    this.drag = Some(Drag {
                        start_x: ev.position.x.as_f32(),
                        start_offset: this.scroll.offset().x.as_f32(),
                    });
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button == Some(MouseButton::Left) {
                    this.drag_to(ev.position.x.as_f32(), cx);
                } else {
                    this.drag_end(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.drag_end(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.drag_end(cx)),
            );
        for item in &items {
            row = row.child(self.render_item(item, cx));
        }
        div()
            .id("ticker")
            .relative()
            .flex_none()
            .w_full()
            .h(px(STRIP_HEIGHT))
            .flex()
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .text_color(theme.foreground)
            .child(paint_probe("ticker"))
            .child(measure(&self.bounds, STRIP.into()))
            .child(row)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_starts_under_its_chip_and_stays_inside_the_strip() {
        assert_eq!(panel_left(300.0, 200.0, 1000.0), 100.0);
        assert_eq!(panel_left(200.0, 200.0, 1000.0), PANEL_MARGIN);
        assert_eq!(
            panel_left(1100.0, 200.0, 1000.0),
            1000.0 - PANEL_WIDTH - PANEL_MARGIN
        );
        // A strip narrower than the panel keeps the margin.
        assert_eq!(panel_left(250.0, 200.0, 300.0), PANEL_MARGIN);
    }
}
