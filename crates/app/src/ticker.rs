//! The Ticker (8.2): a thin strip along the bottom of a window's terminal area with the running
//! Sessions, the ones that need you, card badges and usage. Items are built by
//! [`crate::ticker_model`]. The strip scrolls horizontally when its items overflow (wheel,
//! trackpad, drag); it never scrolls on its own. A 1 second clock re-renders it for the elapsed
//! times, only while it has items.

use std::time::Duration;

use gpui::{
    AnyElement, ClickEvent, Context, Entity, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Render, ScrollHandle, SharedString, Window, div, point,
    prelude::*, px,
};
use gpui_component::ActiveTheme;

use crate::cards_panel::CardsPanel;
use crate::motion::{rubber_band, settle};
use crate::terminal_area::TerminalArea;
use crate::ticker_model::{Dot, TickerAction, TickerItem};
use crate::tokens::{radius, space, text};
use crate::ui::paint_probe;

/// Height of the strip: one line of small text and a little padding.
pub const STRIP_HEIGHT: f32 = 24.0;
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
    /// The strip has items (the clock only re-renders then).
    visible: bool,
}

impl Ticker {
    pub fn new(
        area: Entity<TerminalArea>,
        cards_panel: Entity<CardsPanel>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&area, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |t, cx| {
                    if t.visible {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            area,
            cards_panel,
            scroll: ScrollHandle::new(),
            drag: None,
            moved: false,
            over: 0.0,
            visible: false,
        }
    }

    /// The items the strip shows now.
    pub fn items(&self, cx: &gpui::App) -> Vec<TickerItem> {
        self.area.read(cx).ticker_items()
    }

    /// What a click on an item does.
    pub fn perform(&mut self, action: TickerAction, cx: &mut Context<Self>) {
        match action {
            TickerAction::Focus(terminal) => {
                self.area.update(cx, |a, acx| a.activate(terminal, acx));
            }
            TickerAction::OpenCards(filter) => {
                self.cards_panel
                    .update(cx, |p, pcx| p.set_filter(filter, pcx));
                self.area.update(cx, |a, acx| a.set_cards_open(true, acx));
            }
            TickerAction::None => {}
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
        let action = item.action;
        let mut el = div()
            .id(SharedString::from(format!("ticker-{}", item.id)))
            .flex_none()
            .flex()
            .items_center()
            .gap(space::XS)
            .px(space::XS)
            .rounded(radius::SM)
            .whitespace_nowrap()
            .text_size(text::CAPTION)
            .when(item.emphasis, |d| d.bg(theme.warning.opacity(0.3)))
            .when(clickable, |d| {
                let hover = theme.border;
                d.cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.moved {
                            this.perform(action, cx);
                        }
                    }))
            });
        if let Some(dot) = item.dot {
            let color = match dot {
                Dot::Working => theme.success,
                Dot::Waiting => theme.warning,
                Dot::Idle => theme.muted_foreground,
            };
            el = el.child(div().flex_none().size(space::SM).rounded_full().bg(color));
        }
        let text_color = match item.kind {
            crate::ticker_model::TickerKind::NeedsYou => theme.warning,
            crate::ticker_model::TickerKind::Usage => theme.muted_foreground,
            _ => theme.foreground,
        };
        el.child(div().text_color(text_color).child(item.text.clone()))
            .into_any_element()
    }
}

impl Render for Ticker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.items(cx);
        self.visible = !items.is_empty();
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
            .gap(space::MD)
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
            .child(row)
            .into_any_element()
    }
}
