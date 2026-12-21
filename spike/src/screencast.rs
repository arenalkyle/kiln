//! GPUI panel that paints a Chromium page's CDP screencast and, in take-over
//! mode, forwards mouse and keyboard input back to the page.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui::{
    canvas, div, fill, prelude::*, px, rgb, Bounds, Context, Corners, FocusHandle, Focusable,
    KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollEvent, Task, Window,
};
use serde_json::Value;

use crate::browser::{Browser, Session};
use crate::cdp::{self, Button, MouseKind};

/// Number of panel paints that drew a frame (used by the smoke test).
pub static FRAME_PAINTS: AtomicU64 = AtomicU64::new(0);

/// Sends a full left click (move, press, release) at page coordinates.
pub fn dispatch_click(session: &Session, x: f64, y: f64) {
    for (kind, button) in [
        (MouseKind::Moved, Button::None),
        (MouseKind::Pressed, Button::Left),
        (MouseKind::Released, Button::Left),
    ] {
        session.send(
            "Input.dispatchMouseEvent",
            cdp::mouse_params(kind, x, y, button, 0),
        );
    }
}

fn mods(m: &Modifiers) -> u8 {
    cdp::modifier_bits(m.alt, m.control, m.platform, m.shift)
}

pub struct ScreencastView {
    // Field order matters: the session must drop before the browser dies.
    session: Arc<Session>,
    browser: Browser,
    focus: FocusHandle,
    takeover: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _wake: Task<()>,
}

impl ScreencastView {
    pub fn new(
        browser: Browser,
        session: Session,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rx = session.wake();
        let wake = cx.spawn_in(window, async move |this, cx| {
            while rx.recv_async().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self {
            session: Arc::new(session),
            browser,
            focus: cx.focus_handle(),
            takeover: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            _wake: wake,
        }
    }

    pub fn session(&self) -> &Arc<Session> {
        &self.session
    }

    pub fn browser(&self) -> &Browser {
        &self.browser
    }

    /// Maps a window position to page CSS coordinates via the last frame.
    fn to_page(&self, pos: Point<Pixels>) -> Option<(f64, f64)> {
        let f = self.session.latest()?;
        let b = self.bounds.get();
        let (rx, ry, rw, rh) = cdp::contain_rect(
            b.size.width.as_f32() as f64,
            b.size.height.as_f32() as f64,
            f.meta.device_width,
            f.meta.device_height,
        );
        let x = (pos.x - b.origin.x).as_f32() as f64 - rx;
        let y = (pos.y - b.origin.y).as_f32() as f64 - ry;
        cdp::scale_point(x, y, rw, rh, &f.meta)
    }

    fn mouse(&self, kind: MouseKind, button: Button, pos: Point<Pixels>, m: &Modifiers) {
        if !self.takeover {
            return;
        }
        if let Some((x, y)) = self.to_page(pos) {
            self.session.send(
                "Input.dispatchMouseEvent",
                cdp::mouse_params(kind, x, y, button, mods(m)),
            );
        }
    }

    fn button_of(b: MouseButton) -> Button {
        match b {
            MouseButton::Left => Button::Left,
            MouseButton::Middle => Button::Middle,
            MouseButton::Right => Button::Right,
            _ => Button::None,
        }
    }

    fn on_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.mouse(
            MouseKind::Pressed,
            Self::button_of(ev.button),
            ev.position,
            &ev.modifiers,
        );
    }

    fn on_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        self.mouse(
            MouseKind::Released,
            Self::button_of(ev.button),
            ev.position,
            &ev.modifiers,
        );
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        let b = ev.pressed_button.map_or(Button::None, Self::button_of);
        self.mouse(MouseKind::Moved, b, ev.position, &ev.modifiers);
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        if !self.takeover {
            return;
        }
        // CDP wheel deltas are in CSS pixels, positive = down/right; GPUI deltas
        // are positive when content moves down (scroll up), so invert.
        let d = ev.delta.pixel_delta(px(40.0));
        if let Some((x, y)) = self.to_page(ev.position) {
            self.session.send(
                "Input.dispatchMouseEvent",
                cdp::wheel_params(
                    x,
                    y,
                    -(d.x.as_f32() as f64),
                    -(d.y.as_f32() as f64),
                    mods(&ev.modifiers),
                ),
            );
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if !self.takeover {
            return;
        }
        let k = &ev.keystroke;
        let events: Vec<Value> = cdp::key_events(&k.key, k.key_char.as_deref(), mods(&k.modifiers));
        for e in events {
            self.session.send("Input.dispatchKeyEvent", e);
        }
        cx.stop_propagation();
    }
}

impl Focusable for ScreencastView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ScreencastView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.clone();
        let bounds_cell = self.bounds.clone();
        let takeover = self.takeover;
        let frames = self.session.frame_count();
        let status = match self.session.error() {
            Some(e) => format!("error: {e}"),
            None => format!(
                "{} browser pid {}, {} frames",
                if self.browser.headless {
                    "headless"
                } else {
                    "headed"
                },
                self.browser.pid(),
                frames
            ),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xcccccc))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .p_1()
                    .bg(rgb(0x252526))
                    .text_xs()
                    .child(
                        div()
                            .id("takeover")
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .bg(if takeover {
                                rgb(0x0e639c)
                            } else {
                                rgb(0x3a3a3a)
                            })
                            .cursor_pointer()
                            .child(if takeover {
                                "Taking over (click to release)"
                            } else {
                                "Take over"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.takeover = !this.takeover;
                                window.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(status),
            )
            .child(
                div()
                    .id("screencast")
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .on_scroll(cx.listener(Self::on_scroll))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_down))
                    .on_mouse_down(MouseButton::Right, cx.listener(Self::on_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
                    .on_mouse_up(MouseButton::Right, cx.listener(Self::on_up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_up))
                    .on_mouse_move(cx.listener(Self::on_move))
                    .child(
                        canvas(
                            move |bounds: Bounds<Pixels>, _w, _cx| {
                                bounds_cell.set(bounds);
                                bounds
                            },
                            move |bounds, _, window, _cx| {
                                window.paint_quad(fill(bounds, rgb(0x101010)));
                                let Some(f) = session.latest() else { return };
                                let (x, y, w, h) = cdp::contain_rect(
                                    bounds.size.width.as_f32() as f64,
                                    bounds.size.height.as_f32() as f64,
                                    f.meta.device_width,
                                    f.meta.device_height,
                                );
                                let img = Bounds::new(
                                    bounds.origin + Point::new(px(x as f32), px(y as f32)),
                                    gpui::size(px(w as f32), px(h as f32)),
                                );
                                if window
                                    .paint_image(bounds, img, Corners::default(), f.image, 0, false)
                                    .is_ok()
                                {
                                    FRAME_PAINTS.fetch_add(1, Ordering::Relaxed);
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
    }
}
