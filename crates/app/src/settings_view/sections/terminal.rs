//! Kiln's terminals.

use gpui::{App, Context, Div, div, prelude::*};
use gpui_component::Disableable;
use gpui_component::button::Button;
use kiln_core::Settings;
use kiln_core::settings::{TERMINAL_FONT_SIZE_MAX, TERMINAL_FONT_SIZE_MIN};

use crate::settings_view::{SettingsView, Slot};
use crate::tokens::space;
use crate::ui::{field, value_box};

impl SettingsView {
    fn step_font_size(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next = (self.font_size as i32 + delta)
            .clamp(TERMINAL_FONT_SIZE_MIN as i32, TERMINAL_FONT_SIZE_MAX as i32);
        self.font_size = next as u32;
        self.errors.remove("terminal_font_size");
        cx.notify();
    }
}

pub(super) fn render(view: &SettingsView, cx: &mut Context<SettingsView>) -> Vec<(Slot, Div)> {
    vec![(
        Slot::FontSize,
        field(
            "Terminal text size",
            div()
                .flex()
                .items_center()
                .child(
                    Button::new("font-smaller")
                        .label("\u{2212}")
                        .disabled(view.font_size <= TERMINAL_FONT_SIZE_MIN)
                        .on_click(cx.listener(|this, _, _, cx| this.step_font_size(-1, cx))),
                )
                .child(value_box(format!("{} pt", view.font_size), cx).ml(space::XS))
                .child(
                    Button::new("font-larger")
                        .label("+")
                        .ml(space::XS)
                        .disabled(view.font_size >= TERMINAL_FONT_SIZE_MAX)
                        .on_click(cx.listener(|this, _, _, cx| this.step_font_size(1, cx))),
                ),
            Some(
                "Every open terminal changes when you save. Text outside terminals does not change.",
            ),
            view.err("terminal_font_size"),
            cx,
        ),
    )]
}

/// At `s.terminal_font_size = view.font_size;`: Out of range only when the file held one:
/// validate_settings reports it.
pub(super) fn apply(view: &mut SettingsView, s: &mut Settings, _cx: &App) {
    s.terminal_font_size = view.font_size;
}
