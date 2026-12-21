//! Small UI helpers shared by the screens.

use std::sync::Mutex;

use gpui::{App, Div, IntoElement, SharedString, div, prelude::*, px};
use gpui_component::ActiveTheme;

/// Names of screens that have painted at least once (read by `--smoke`).
static PAINTED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

pub fn has_painted(name: &'static str) -> bool {
    PAINTED.lock().map(|p| p.contains(&name)).unwrap_or(false)
}

/// An invisible element that records that screen `name` reached paint.
pub fn paint_probe(name: &'static str) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |_, _, _, _| {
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
        .gap_1()
        .child(div().text_sm().child(label.into()))
        .child(body);
    if let Some(h) = hint {
        col = col.child(
            div()
                .text_xs()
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
        .text_xs()
        .text_color(cx.theme().danger)
        .child(message.to_string())
}

/// A bordered read-only value box (paths and similar).
pub fn value_box(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px_3()
        .py_1()
        .min_h(px(32.0))
        .border_1()
        .border_color(cx.theme().border)
        .rounded_md()
        .text_sm()
        .child(text.into())
}
