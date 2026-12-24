//! The screencast panel beside a Session's terminal (12.2): the Session browser's page, and
//! take-over input. The connection and the protocol are `kiln_core::cdp`; this view decodes the
//! newest frame off the UI thread and draws it.
//!
//! Keys reach the page only while the user has taken over *and* the panel has focus.

use std::cell::Cell;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, ClickEvent, Context, Corners, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    KeyUpEvent, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, RenderImage, ScrollEvent, Window, canvas, div, prelude::*,
    px, size,
};
use gpui_component::button::{Button as UiButton, ButtonVariants};
use gpui_component::{ActiveTheme, Sizable};
use kiln_core::cdp::{self, Command, Endpoint, FrameMeta, InputState, Screencast, Status};

use crate::motion::{busy_after, pulse};
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::{Pulses, paint_probe};

/// Largest frame decoded; the screencast asks for 1280x800.
const MAX_SIDE: u32 = 4096;
const MAC: bool = cfg!(target_os = "macos");

pub struct BrowserPanel {
    /// `None` once stopped.
    cast: Option<Screencast>,
    focus: FocusHandle,
    takeover: bool,
    input: InputState,
    image: Option<(Arc<RenderImage>, FrameMeta)>,
    status: Status,
    url: String,
    /// Where the page was last painted, for mapping the pointer.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    headed: bool,
    pulses: Pulses,
}

/// At `for pixel in rgba.pixels_mut()`: `RenderImage` wants BGRA.
fn decode(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    let mut reader = image::ImageReader::with_format(Cursor::new(jpeg), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    let mut rgba = reader.decode().ok()?.into_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

fn modifiers(m: Modifiers) -> cdp::Modifiers {
    cdp::Modifiers {
        alt: m.alt,
        ctrl: m.control,
        meta: m.platform,
        shift: m.shift,
    }
}

fn button(b: MouseButton) -> Option<cdp::Button> {
    match b {
        MouseButton::Left => Some(cdp::Button::Left),
        MouseButton::Right => Some(cdp::Button::Right),
        MouseButton::Middle => Some(cdp::Button::Middle),
        MouseButton::Navigate(_) => None,
    }
}

impl BrowserPanel {
    /// At `cx.spawn(async move |this, cx|`: Decodes one frame at a time; frames that arrive
    /// meanwhile replace each other.
    pub fn new(endpoint: Endpoint, headed: bool, cx: &mut Context<Self>) -> Self {
        let cast = Screencast::connect(endpoint);
        let wake = cast.wake();
        cx.spawn(async move |this, cx| {
            let mut seen = 0;
            loop {
                let Ok(next) = this.update(cx, |p, cx| {
                    p.sync(cx);
                    p.cast
                        .as_ref()
                        .and_then(Screencast::latest)
                        .filter(|f| f.seq > seen)
                }) else {
                    break;
                };
                if let Some(frame) = next {
                    seen = frame.seq;
                    let meta = frame.meta;
                    let decoded = cx
                        .background_executor()
                        .spawn(async move { decode(&frame.jpeg) })
                        .await;
                    if let Some(image) = decoded
                        && this.update(cx, |p, cx| p.show(image, meta, cx)).is_err()
                    {
                        break;
                    }
                } else if wake.recv_async().await.is_err() {
                    let _ = this.update(cx, |p, cx| p.sync(cx));
                    break;
                }
            }
        })
        .detach();
        cx.on_release(|this: &mut Self, cx| {
            if let Some((image, _)) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            cast: Some(cast),
            focus: cx.focus_handle(),
            takeover: false,
            input: InputState::default(),
            image: None,
            status: Status::Connecting,
            url: String::new(),
            bounds: Rc::default(),
            headed,
            pulses: Pulses::default(),
        }
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(cast) = &self.cast else { return };
        let (status, url) = (cast.status(), cast.url());
        if status != self.status || url != self.url {
            if matches!(status, Status::Ended(_)) {
                self.takeover = false;
                self.input = InputState::default();
            }
            self.status = status;
            self.url = url;
            cx.notify();
        }
    }

    /// At `cx.drop_image(old, None);`: Or the GPU atlas keeps every frame.
    fn show(&mut self, image: Arc<RenderImage>, meta: FrameMeta, cx: &mut Context<Self>) {
        if let Some((old, _)) = self.image.replace((image, meta)) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    /// Ends the screencast (the Session ended or the panel closes).
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.cast.take().is_some() {
            self.takeover = false;
            self.input = InputState::default();
            self.status = Status::Ended("the Session ended".into());
            cx.notify();
        }
    }

    /// No frames are asked for while the panel is behind another tab.
    pub fn set_visible(&mut self, visible: bool) {
        if !visible {
            self.release_input();
        }
        if let Some(cast) = &self.cast {
            cast.set_paused(!visible);
        }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    pub fn has_frame(&self) -> bool {
        self.image.is_some()
    }

    pub fn set_takeover(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on == self.takeover || self.status != Status::Live {
            return;
        }
        self.takeover = on;
        if on {
            window.focus(&self.focus, cx);
            self.pulses.fire("takeover");
        } else {
            self.release_input();
        }
        cx.notify();
    }

    fn send(&self, commands: Vec<Command>) {
        if let Some(cast) = &self.cast {
            cast.send(commands);
        }
    }

    fn release_input(&mut self) {
        let commands = self.input.release_all();
        self.send(commands);
    }

    /// The gate for everything typed.
    fn takes_keys(&self, window: &Window) -> bool {
        self.takeover && self.focus.is_focused(window)
    }

    fn page_point(&self, at: Point<Pixels>) -> Option<(f64, f64)> {
        let (_, meta) = self.image.as_ref()?;
        let b = self.bounds.get();
        cdp::to_page(
            f64::from((at.x - b.origin.x).as_f32()),
            f64::from((at.y - b.origin.y).as_f32()),
            f64::from(b.size.width.as_f32()),
            f64::from(b.size.height.as_f32()),
            meta,
        )
    }

    /// At `cx.read_from_clipboard()`: The headless browser has no clipboard of the user's: hand it
    /// the text.
    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.takes_keys(window) {
            return;
        }
        let k = &ev.keystroke;
        let commands = if k.modifiers.secondary(cx) && k.key == "v" {
            cx.read_from_clipboard()
                .and_then(|c| c.text())
                .map(|t| InputState::insert_text(&t))
                .unwrap_or_default()
        } else {
            self.input.key_down(
                &k.key,
                k.key_char.as_deref(),
                modifiers(k.modifiers),
                ev.is_held,
                MAC,
            )
        };
        self.send(commands);
        cx.stop_propagation();
    }

    fn on_key_up(&mut self, ev: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.takes_keys(window) {
            let commands = self.input.key_up(&ev.keystroke.key);
            self.send(commands);
            cx.stop_propagation();
        }
    }

    fn on_modifiers(
        &mut self,
        ev: &ModifiersChangedEvent,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        if self.takes_keys(window) {
            let commands = self.input.modifiers_changed(modifiers(ev.modifiers));
            self.send(commands);
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.takeover
            && let (Some(b), Some(at)) = (button(ev.button), self.page_point(ev.position))
        {
            let commands = self
                .input
                .mouse_down(b, at, modifiers(ev.modifiers), ev.click_count);
            self.send(commands);
        }
    }

    /// At `if let (Some(b), Some(at)) = (button(ev.button), …`: Only releases what was pressed, so
    /// it needs no gate.
    fn on_mouse_up(&mut self, ev: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        if let (Some(b), Some(at)) = (button(ev.button), self.page_point(ev.position)) {
            let commands = self
                .input
                .mouse_up(b, at, modifiers(ev.modifiers), ev.click_count);
            self.send(commands);
        }
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        if self.takeover
            && let Some(at) = self.page_point(ev.position)
        {
            let commands = self.input.mouse_move(at, modifiers(ev.modifiers));
            self.send(commands);
        }
    }

    /// At `let d = ev.delta.pixel_delta(px(40.0));`: CDP counts down and right as positive, GPUI
    /// the other way round.
    fn on_wheel(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.takeover
            && let Some(at) = self.page_point(ev.position)
        {
            let d = ev.delta.pixel_delta(px(40.0));
            let commands = self.input.wheel(
                at,
                -f64::from(d.x.as_f32()),
                -f64::from(d.y.as_f32()),
                modifiers(ev.modifiers),
            );
            self.send(commands);
            cx.stop_propagation();
        }
    }

    fn status_line(&self, window: &Window) -> String {
        match &self.status {
            Status::Connecting => "Connecting to the browser".into(),
            Status::Ended(why) => format!("Browser closed: {why}"),
            Status::Live if self.takeover && !self.focus.is_focused(window) => {
                "Click the page to type".into()
            }
            Status::Live if self.headed => format!("Headed browser · {}", self.url),
            Status::Live => self.url.clone(),
        }
    }
}

impl Focusable for BrowserPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for BrowserPanel {
    /// At `if self.input.is_holding() && …`: Focus moved elsewhere: nothing stays held down in the
    /// page.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.input.is_holding() && !self.focus.is_focused(window) {
            self.release_input();
        }
        let theme = cx.theme().clone();
        let takeover = self.takeover;
        let take = UiButton::new("browser-takeover")
            .small()
            .h(HIT_TARGET)
            .label(if takeover { "Release" } else { "Take over" })
            .when(!takeover, |b| b.primary())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let on = !this.takeover;
                this.set_takeover(on, window, cx);
            }));
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(space::SM)
            .h(HIT_TARGET)
            .px(space::SM)
            .border_b_1()
            .border_color(theme.border)
            .when(self.status == Status::Live, |d| {
                d.child(div().relative().child(take).children(pulse(
                    "browser-takeover-pulse",
                    self.pulses.count("takeover"),
                    theme.primary,
                )))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::SMALL)
                    .text_color(theme.muted_foreground)
                    .child(self.status_line(window)),
            );

        let bounds = self.bounds.clone();
        let shown = self.image.clone();
        let picture = canvas(
            move |b, _, _| bounds.set(b),
            move |b, (), window, _| {
                let Some((image, meta)) = shown else { return };
                let (x, y, w, h) = cdp::contain_rect(
                    f64::from(b.size.width.as_f32()),
                    f64::from(b.size.height.as_f32()),
                    meta.device_width,
                    meta.device_height,
                );
                #[allow(clippy::cast_possible_truncation)]
                let target = Bounds::new(
                    b.origin + Point::new(px(x as f32), px(y as f32)),
                    size(px(w as f32), px(h as f32)),
                );
                let _ = window.paint_image(b, target, Corners::default(), image, 0, false);
            },
        )
        .size_full();

        let mut page = div()
            .id("browser-page")
            .relative()
            .flex_1()
            .min_h_0()
            .bg(theme.muted)
            .track_focus(&self.focus)
            .key_context("BrowserPanel")
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_modifiers_changed(cx.listener(Self::on_modifiers))
            .on_scroll(cx.listener(Self::on_wheel))
            .on_mouse_move(cx.listener(Self::on_mouse_move));
        for b in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            page = page
                .on_mouse_down(b, cx.listener(Self::on_mouse_down))
                .on_mouse_up(b, cx.listener(Self::on_mouse_up))
                .on_mouse_up_out(b, cx.listener(Self::on_mouse_up));
        }
        let page = page
            .child(picture)
            .when(self.image.is_some(), |d| {
                d.child(paint_probe("browser-frame"))
            })
            .when(
                self.image.is_none() && self.status == Status::Connecting,
                |d| {
                    d.child(busy_after(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(text::SMALL)
                            .text_color(theme.muted_foreground)
                            .child("Connecting…"),
                        "browser-busy",
                    ))
                },
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(if takeover {
                theme.primary
            } else {
                theme.border
            })
            .child(header)
            .child(page)
    }
}
