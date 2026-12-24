//! Kiln's terminals.

use gpui::{Context, Div, div, prelude::*};
use gpui_component::Disableable;
use gpui_component::button::Button;
use kiln_core::settings::{TERMINAL_FONT_SIZE_MAX, TERMINAL_FONT_SIZE_MIN};

use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Part, Section, Setting};
use crate::tokens::space;
use crate::ui::value_box;

impl SettingsView {
    fn step_font_size(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next = (self.font_size as i32 + delta)
            .clamp(TERMINAL_FONT_SIZE_MIN as i32, TERMINAL_FONT_SIZE_MAX as i32);
        self.font_size = next as u32;
        self.errors.remove("terminal_font_size");
        cx.notify();
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Terminal",
    rows: &[
        Setting {
            key: "terminal_font_size",
            name: "Terminal text size",
            description: "Every open terminal changes when you save. Text outside terminals does \
                          not change.",
            default: "14 pt",
            changes: Part::Terminal,
            control: Some(Control {
                labelled: false,
                draw: draw_font_size,
                // Out of range only when the file held one: validate_settings reports it.
                store: |view, s, _, _| s.terminal_font_size = view.font_size,
                reset: Some(|view, s, _, cx| {
                    view.font_size = s.terminal_font_size;
                    view.errors.remove("terminal_font_size");
                    cx.notify();
                }),
            }),
        },
        Setting::hidden(
            "shell",
            "Shell",
            "The command of the shell in new terminals.",
            "The system's shell",
            Part::Terminal,
        ),
    ],
};

fn draw_font_size(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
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
        )
}
