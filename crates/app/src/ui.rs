//! Small UI helpers shared by the screens.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{App, Div, IntoElement, SharedString, div, prelude::*, px};
use gpui_component::ActiveTheme;

use crate::tokens::{HIT_TARGET, radius, space, text};

/// How long after a success its element still counts as pulsing. An element drawn later (scrolled
/// back to, reopened) must not flash again.
const PULSE_FRESH: Duration = Duration::from_secs(1);

/// The window class Linux desktops match against `kiln.desktop`.
pub const APP_ID: &str = "kiln";

/// The window icon, used by X11 only: Windows takes the executable's, macOS the bundle's.
pub fn window_icon() -> Option<Arc<image::RgbaImage>> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let png = include_bytes!("../../../assets/icons/hicolor/128x128/apps/kiln.png");
    image::load_from_memory(png)
        .ok()
        .map(|i| Arc::new(i.into_rgba8()))
}

/// Which elements a view should pulse: one entry per element that just succeeded.
#[derive(Default)]
pub struct Pulses {
    next: u64,
    fired: HashMap<SharedString, (u64, Instant)>,
}

impl Pulses {
    pub fn fire(&mut self, key: impl Into<SharedString>) {
        self.fire_at(key.into(), Instant::now());
    }

    fn fire_at(&mut self, key: SharedString, now: Instant) {
        self.next += 1;
        self.fired.insert(key, (self.next, now));
    }

    /// The count to hand to [`crate::motion::pulse`]; 0 when there is nothing to show.
    pub fn count(&self, key: &str) -> u64 {
        self.count_at(key, Instant::now())
    }

    fn count_at(&self, key: &str, now: Instant) -> u64 {
        match self.fired.get(key) {
            Some((n, at)) if now.duration_since(*at) < PULSE_FRESH => *n,
            _ => 0,
        }
    }
}

/// A centred box of at least [`HIT_TARGET`] in both directions, for small controls.
pub fn hit_box() -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(HIT_TARGET)
        .h(HIT_TARGET)
}

/// Names of screens that have painted at least once (read by `--smoke`).
static PAINTED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

pub fn has_painted(name: &'static str) -> bool {
    PAINTED.lock().map(|p| p.contains(&name)).unwrap_or(false)
}

/// An invisible element that records that screen `name` reached paint.
pub fn paint_probe(name: &'static str) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |_bounds, _, _, _| {
            #[cfg(test)]
            BOUNDS.with_borrow_mut(|b| b.insert(name, _bounds));
            if let Ok(mut p) = PAINTED.lock()
                && !p.contains(&name)
            {
                p.push(name);
            }
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
thread_local! {
    static BOUNDS: std::cell::RefCell<std::collections::HashMap<&'static str, gpui::Bounds<gpui::Pixels>>> =
        Default::default();
}

/// Where the [`paint_probe`] with `name` last painted on this thread.
#[cfg(test)]
pub fn painted_bounds(name: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    BOUNDS.with_borrow(|b| b.get(name).copied())
}

/// Window-level container: theme background, vertical stack.
pub fn screen(cx: &App) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(cx.theme().background)
        .text_color(cx.theme().foreground)
}

/// A labelled form field with an optional inline error and hint.
pub fn field(
    label: impl Into<SharedString>,
    body: impl IntoElement,
    hint: Option<&str>,
    error: Option<&str>,
    cx: &App,
) -> Div {
    let mut col = div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .child(div().text_size(text::BODY).child(label.into()))
        .child(body);
    if let Some(h) = hint {
        col = col.child(
            div()
                .text_size(text::SMALL)
                .text_color(cx.theme().muted_foreground)
                .child(h.to_string()),
        );
    }
    if let Some(e) = error {
        col = col.child(error_text(e, cx));
    }
    col
}

pub fn error_text(message: &str, cx: &App) -> Div {
    div()
        .text_size(text::SMALL)
        .text_color(cx.theme().danger)
        .child(message.to_string())
}

/// A bordered read-only value box (paths and similar).
pub fn value_box(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px(space::MD)
        .py(space::XS)
        .min_h(px(32.0))
        .border_1()
        .border_color(cx.theme().border)
        .rounded(radius::MD)
        .bg(cx.theme().popover)
        .text_size(text::BODY)
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pulse_is_new_each_time_and_expires() {
        let mut p = Pulses::default();
        let t = Instant::now();
        assert_eq!(p.count_at("row", t), 0);
        p.fire_at("row".into(), t);
        let first = p.count_at("row", t);
        assert!(first > 0);
        assert_eq!(p.count_at("other", t), 0);
        p.fire_at("row".into(), t);
        assert!(p.count_at("row", t) > first);
        assert_eq!(p.count_at("row", t + PULSE_FRESH), 0);
    }
}
