use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, App, BorderStyle, Bounds, ClickEvent, ContentMask, Context, CursorStyle, Div,
    HitboxBehavior, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Window,
    anchored, canvas, div, fill, point, prelude::*, px, quad, size,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Sizable, Theme};
use kiln_core::result_record::Picture;

use super::result::shots;
use super::{CardsPanel, ViewerBack, ViewerMove};
use crate::image_view::{self, card_image, fit, surface};
use crate::selectable;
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
                .and_then(|r| {
                    let found = shots(&r).find(|(index, _)| *index == shot.index);
                    found.map(|(_, picture)| picture.clone())
                })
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
                self.compared(before, after, &theme, cx),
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
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.dragging &= ev.pressed_button == Some(MouseButton::Left);
                if this.dragging {
                    this.drag_divider(ev.position.x, cx);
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

    fn drag_divider(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let at = self.fitted.get();
        self.look
            .drag_to((x - at.left()) / at.size.width.max(px(1.0)));
        cx.notify();
    }

    fn compared(&self, before: &str, after: &str, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let label = |id: &'static str, name: &'static str| {
            div().child(selectable::text(id, name.to_owned()))
        };
        let labels = div()
            .flex()
            .justify_between()
            .text_size(text::CAPTION)
            .text_color(theme.muted_foreground)
            .child(label("viewer-before", "Before"))
            .child(label("viewer-after", "After"));
        let column = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(space::XS)
            .child(labels);
        let (Some(old), Some(new)) = (loaded(before, cx), loaded(after, cx)) else {
            return column.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(space::SM)
                    .child(single(before, theme, cx).flex_1())
                    .child(single(after, theme, cx).flex_1()),
            );
        };
        column.child(
            div()
                .flex_1()
                .min_h_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        this.dragging = true;
                        this.drag_divider(ev.position.x, cx);
                    }),
                )
                .child(wipe(old, new, self.look.split, self.fitted.clone(), theme)),
        )
    }
}

fn wipe(
    old: image_view::Picture,
    new: image_view::Picture,
    split: f32,
    fitted: Rc<Cell<Bounds<Pixels>>>,
    theme: &Theme,
) -> impl IntoElement + use<> {
    let (ground, line, knob) = (theme.background, theme.primary, theme.popover);
    canvas(
        move |area, window, cx| {
            let shown = |p: &image_view::Picture| fit(p.width as f32, p.height as f32, area);
            let at = shown(&old).union(&shown(&new));
            fitted.set(at);
            let sides = [&new, &old].map(|picture| {
                let mut side = div()
                    .w(area.size.width)
                    .h(area.size.height)
                    .child(surface(picture))
                    .into_any_element();
                side.prepaint_as_root(area.origin, area.size.into(), window, cx);
                side
            });
            let x = at.left() + at.size.width * split;
            let handle = Bounds::new(
                point(x - px(HANDLE / 2.0), at.center().y - px(HANDLE / 2.0)),
                size(px(HANDLE), px(HANDLE)),
            );
            let hitbox = window.insert_hitbox(handle, HitboxBehavior::Normal);
            (at, x, sides, hitbox)
        },
        move |area, (at, x, [mut new, mut old], hitbox), window, cx| {
            new.paint(window, cx);
            let bounds = Bounds::from_corners(area.origin, point(x, area.bottom()));
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(fill(bounds, ground));
                old.paint(window, cx);
            });
            let divider = Bounds::new(point(x - px(1.0), at.top()), size(px(2.0), at.size.height));
            window.paint_quad(fill(divider, line));
            window.paint_quad(quad(
                hitbox.bounds,
                px(HANDLE / 2.0),
                knob,
                px(2.0),
                line,
                BorderStyle::default(),
            ));
            window.set_cursor_style(CursorStyle::ResizeColumn, &hitbox);
        },
    )
    .size_full()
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
