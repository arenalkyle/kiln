use std::path::Path;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Window, anchored, div, point, prelude::*, px, relative,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Sizable, Theme};
use kiln_core::result_record::Picture;

use super::result::shots;
use super::{CardsPanel, ViewerBack, ViewerMove};
use crate::image_view::{self, card_image, surface};
use crate::tokens::{HIT_TARGET, space, text};
use crate::wide_view::picture_name;

const HANDLE: f32 = 28.0;

impl CardsPanel {
    pub fn render_viewer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let picture = self.look.open.clone().and_then(|shot| {
            self.views(cx)
                .into_iter()
                .find(|v| v.id == shot.card)
                .and_then(|v| v.result)
                .and_then(|r| shots(&r).nth(shot.index).cloned())
        });
        let Some(picture) = picture.filter(|_| self.is_open(cx)) else {
            self.look.open = None;
            if self.is_open(cx) && self.viewer_focus.contains_focused(window, cx) {
                window.focus(&self.focus, cx);
            }
            return None;
        };
        if !self.viewer_focus.contains_focused(window, cx) {
            window.focus(&self.viewer_focus, cx);
        }
        let theme = cx.theme().clone();
        let view = window.viewport_size();
        let box_width = view.width - space::LG * 2.0;
        let (caption, body) = match &picture {
            Picture::One { file, caption } => {
                (title(caption, file), single(file, &theme, cx).flex_1())
            }
            Picture::Pair {
                before,
                after,
                caption,
            } => (
                title(caption, after),
                self.compared(before, after, box_width, &theme, cx),
            ),
        };
        let viewer = div()
            .id("card-viewer")
            .key_context("KilnViewer")
            .track_focus(&self.viewer_focus)
            .role(Role::Dialog)
            .aria_label("Picture")
            .on_action(cx.listener(|this, _: &ViewerBack, window, cx| {
                this.close_viewer(window, cx);
            }))
            .on_action(cx.listener(|this, by: &ViewerMove, _, cx| {
                this.look.nudge(by.0 as f32 / 100.0);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                this.dragging &= ev.pressed_button == Some(MouseButton::Left);
                if this.dragging {
                    this.drag_divider(ev.position.x, box_width, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.dragging = false),
            )
            .occlude()
            .w(view.width)
            .h(view.height)
            .flex()
            .flex_col()
            .gap(space::SM)
            .p(space::LG)
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text::BODY)
                            .child(caption),
                    )
                    .child(
                        Button::new("card-viewer-close")
                            .small()
                            .h(HIT_TARGET)
                            .ghost()
                            .label("Close")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_viewer(window, cx);
                            })),
                    ),
            )
            .child(body);
        Some(
            anchored()
                .position(point(px(0.0), px(0.0)))
                .child(viewer)
                .into_any_element(),
        )
    }

    fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shot) = self.look.open.clone() else {
            return;
        };
        self.look.back();
        if let Some(focus) = self.card_focus.get(&shot.card) {
            window.focus(focus, cx);
        }
        cx.notify();
    }

    fn drag_divider(&mut self, x: Pixels, width: Pixels, cx: &mut Context<Self>) {
        self.look.drag_to((x - space::LG) / width);
        cx.notify();
    }

    fn compared(
        &self,
        before: &str,
        after: &str,
        width: Pixels,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let (Some(old), Some(new)) = (loaded(before, cx), loaded(after, cx)) else {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(space::SM)
                .child(single(before, theme, cx).flex_1())
                .child(single(after, theme, cx).flex_1());
        };
        let at = width * self.look.split;
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w(width)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.dragging = true;
                    this.drag_divider(ev.position.x, width, cx);
                }),
            )
            .child(div().absolute().inset_0().child(surface(&new)))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(at)
                    .overflow_hidden()
                    .bg(theme.background)
                    .child(div().w(width).h_full().child(surface(&old))),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .left(at - px(1.0))
                    .w(px(2.0))
                    .bg(theme.primary),
            )
            .child(
                div()
                    .absolute()
                    .top(relative(0.5))
                    .mt(px(-HANDLE / 2.0))
                    .left(at - px(HANDLE / 2.0))
                    .size(px(HANDLE))
                    .rounded_full()
                    .border_2()
                    .border_color(theme.primary)
                    .bg(theme.popover)
                    .cursor_col_resize(),
            )
    }
}

fn loaded(file: &str, cx: &mut App) -> Option<image_view::Picture> {
    card_image(file).and_then(|path| image_view::cached(&path, cx))
}

fn title(caption: &str, file: &str) -> String {
    if caption.is_empty() {
        picture_name(Path::new(file))
    } else {
        caption.to_owned()
    }
}

fn single(file: &str, theme: &Theme, cx: &mut App) -> Div {
    let area = div().min_w_0().min_h_0();
    match loaded(file, cx) {
        Some(picture) => area.child(surface(&picture)),
        None => area
            .flex()
            .items_center()
            .justify_center()
            .text_size(text::BODY)
            .text_color(theme.muted_foreground)
            .child(picture_name(Path::new(file))),
    }
}
