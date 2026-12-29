//! The pop-ups at the bottom right: warnings and Kiln's own messages, all of one size. The one
//! stack is drawn by the focused window, above its activity log.

use std::time::Duration;

use gpui::{
    Context, EventEmitter, IntoElement, Render, SharedString, Task, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme, Icon, Sizable};

use crate::motion::wipe_in;
use crate::popups_model::{Popup, PopupKind, Queue};
use crate::tokens::{HIT_TARGET, radius, space, text};

/// How often the time left is reckoned.
const TICK: Duration = Duration::from_millis(50);
pub const WIDTH: f32 = 300.0;
/// Room for three lines, whatever the text.
const HEIGHT: f32 = 64.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PopupEvent {
    /// "Seen" on the pop-up with this key.
    Seen(String),
    /// "+n" was pressed: the inbox has them.
    More,
}

#[derive(Default)]
pub struct Popups {
    queue: Queue,
    ticking: Option<Task<()>>,
}

impl EventEmitter<PopupEvent> for Popups {}

impl Popups {
    pub fn push(&mut self, popup: Popup, cx: &mut Context<Self>) {
        self.queue.push(popup, cx.background_executor().now());
        if self.ticking.is_none() {
            self.ticking = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let Ok(done) = this.update(cx, |p, cx| p.tick(cx)) else {
                        break;
                    };
                    if done {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }

    /// True when there is nothing left to time.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        if self.queue.advance(cx.background_executor().now()) {
            cx.notify();
        }
        let done = self.queue.is_empty();
        if done {
            self.ticking = None;
        }
        done
    }

    pub fn remove(&mut self, key: &str, cx: &mut Context<Self>) {
        self.queue.remove(key, cx.background_executor().now());
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.queue.clear();
        cx.notify();
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// The pop-ups on screen, the lowest first.
    #[cfg(test)]
    pub fn shown(&self) -> Vec<Popup> {
        self.queue.shown().cloned().collect()
    }

    fn hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.queue.advance(cx.background_executor().now());
        self.queue.hovered = hovered;
    }
}

impl Render for Popups {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.queue.is_empty() {
            return div().into_any_element();
        }
        let theme = cx.theme().clone();
        let more = self.queue.waiting();
        let cards: Vec<_> = self
            .queue
            .shown()
            .enumerate()
            .map(|(place, popup)| {
                let key = popup.key.clone();
                let words = SharedString::from(popup.text.clone());
                let full = words.clone();
                let (icon, color) = match popup.kind {
                    PopupKind::Warning | PopupKind::Limit => {
                        (Some("icons/triangle-alert.svg"), theme.warning)
                    }
                    PopupKind::Error => (Some("icons/triangle-alert.svg"), theme.danger),
                    PopupKind::Plain => (None, theme.popover_foreground),
                };
                let card = div()
                    .debug_selector(move || format!("popup-{place}"))
                    .w(px(WIDTH))
                    .h(px(HEIGHT))
                    .flex()
                    .items_center()
                    .gap(space::XS)
                    .px(space::SM)
                    .rounded(radius::LG)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .occlude()
                    .child(div().flex_none().w(px(14.0)).children(
                        icon.map(|path| Icon::empty().path(path).xsmall().text_color(color)),
                    ))
                    .child(
                        div()
                            .id(SharedString::from(format!("popup-text-{key}")))
                            .flex_1()
                            .min_w_0()
                            .line_clamp(3)
                            .text_size(text::CAPTION)
                            .text_color(color)
                            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                            .child(words),
                    )
                    .child(
                        div()
                            .flex_none()
                            .debug_selector(move || format!("popup-seen-{place}"))
                            .child(
                                Button::new(SharedString::from(format!("popup-seen-{key}")))
                                    .small()
                                    .h(HIT_TARGET)
                                    .label("Seen")
                                    .on_click(cx.listener({
                                        let key = key.clone();
                                        move |_, _, _, cx| {
                                            cx.stop_propagation();
                                            cx.emit(PopupEvent::Seen(key.clone()));
                                        }
                                    })),
                            ),
                    );
                wipe_in(SharedString::from(format!("popup-in-{key}")), card)
            })
            .collect();
        div()
            .id("popups")
            .flex()
            .flex_col()
            .items_end()
            .gap(space::XS)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.hover(*hovered, cx)))
            .children((more > 0).then(|| {
                div().debug_selector(|| "popup-more".to_owned()).child(
                    Button::new("popup-more")
                        .small()
                        .ghost()
                        .h(HIT_TARGET)
                        .label(format!("+{more}"))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(PopupEvent::More))),
                )
            }))
            // The oldest is the lowest.
            .children(cards.into_iter().rev())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};

    /// The stack anchored as the feed anchors it; "Seen" removes, as the hub does.
    struct Corner {
        popups: Entity<Popups>,
    }

    impl Render for Corner {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().relative().child(
                div()
                    .absolute()
                    .right(space::MD)
                    .bottom(space::SM)
                    .child(self.popups.clone()),
            )
        }
    }

    fn corner(cx: &mut TestAppContext) -> (Entity<Popups>, &mut VisualTestContext) {
        cx.update(gpui_component::init);
        let (view, cx) = cx.add_window_view(|_, cx| {
            let popups = cx.new(|_| Popups::default());
            cx.subscribe(&popups, |_, popups, ev, cx| {
                if let PopupEvent::Seen(key) = ev {
                    popups.update(cx, |p, cx| p.remove(key, cx));
                }
            })
            .detach();
            Corner { popups }
        });
        let popups = view.read_with(cx, |v, _| v.popups.clone());
        (popups, cx)
    }

    fn push(popups: &Entity<Popups>, key: &str, text: &str, cx: &mut VisualTestContext) {
        let popup = Popup {
            key: key.into(),
            kind: PopupKind::Warning,
            text: text.into(),
        };
        popups.update(cx, |p, cx| p.push(popup, cx));
        cx.run_until_parked();
    }

    /// Runs the clock on a tick at a time.
    fn pass(ms: u64, cx: &mut VisualTestContext) {
        for _ in 0..ms / 50 {
            cx.executor().advance_clock(TICK);
            cx.run_until_parked();
        }
    }

    fn keys(popups: &Entity<Popups>, cx: &mut VisualTestContext) -> Vec<String> {
        popups.read_with(cx, |p, _| p.shown().into_iter().map(|p| p.key).collect())
    }

    fn bounds(name: &'static str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
        cx.debug_bounds(name).expect(name)
    }

    #[gpui::test]
    fn a_short_and_a_long_text_have_the_same_bounds_and_button(cx: &mut TestAppContext) {
        let (popups, cx) = corner(cx);
        push(&popups, "a", &"x".repeat(10), cx);
        let short = (bounds("popup-0", cx), bounds("popup-seen-0", cx));
        popups.update(cx, |p, cx| p.clear(cx));
        push(&popups, "b", &"word ".repeat(60), cx);
        assert_eq!((bounds("popup-0", cx), bounds("popup-seen-0", cx)), short);
    }

    #[gpui::test]
    fn three_show_above_each_other_and_seen_leaves_the_button_in_place(cx: &mut TestAppContext) {
        let (popups, cx) = corner(cx);
        for key in ["1", "2", "3", "4"] {
            push(&popups, key, key, cx);
        }
        assert_eq!(keys(&popups, cx), ["1", "2", "3"]);
        assert!(cx.debug_bounds("popup-3").is_none());
        assert!(cx.debug_bounds("popup-more").is_some());
        assert!(bounds("popup-1", cx).bottom() <= bounds("popup-0", cx).top());
        // The wipe that brings a pop-up in clips it until it is done.
        pass(1000, cx);
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let lowest = bounds("popup-seen-0", cx);
        cx.simulate_click(lowest.center(), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(keys(&popups, cx), ["2", "3", "4"]);
        assert!(cx.debug_bounds("popup-more").is_none());
        assert_eq!(bounds("popup-seen-0", cx), lowest);
    }

    #[gpui::test]
    fn one_leaves_after_five_seconds(cx: &mut TestAppContext) {
        let (popups, cx) = corner(cx);
        push(&popups, "a", "a", cx);
        pass(4900, cx);
        assert_eq!(keys(&popups, cx), ["a"]);
        pass(200, cx);
        assert!(keys(&popups, cx).is_empty());
    }

    #[gpui::test]
    fn the_pointer_over_one_holds_them_all(cx: &mut TestAppContext) {
        let (popups, cx) = corner(cx);
        push(&popups, "a", "a", cx);
        push(&popups, "b", "b", cx);
        let over = bounds("popup-1", cx).center();
        cx.simulate_mouse_move(over, None, Modifiers::default());
        pass(6000, cx);
        assert_eq!(keys(&popups, cx), ["a", "b"]);
    }
}
