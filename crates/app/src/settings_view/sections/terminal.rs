//! Kiln's terminals.

use gpui::{Context, Div, SharedString, Window, div, prelude::*};
use gpui_component::button::Button;
use gpui_component::input::Input;
use gpui_component::{Disableable, Selectable};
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

    pub fn set_shell(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.to_string();
        self.shell
            .update(cx, |i, cx| i.set_value(value, window, cx));
        self.errors.remove("shell");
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
                store: |view, s, _, _| s.terminal_font_size = view.font_size,
                reset: Some(|view, s, _, cx| {
                    view.font_size = s.terminal_font_size;
                    view.errors.remove("terminal_font_size");
                    cx.notify();
                }),
            }),
        },
        Setting {
            key: "shell",
            name: "Shell",
            description: "The shell of new terminals: the system's, one found on this PC, or a \
                          command. Open terminals keep theirs.",
            default: "The system's shell",
            changes: Part::Terminal,
            control: Some(Control {
                labelled: false,
                draw: draw_shell,
                store: |view, s, _, cx| {
                    s.shell = view.shell.read(cx).value().trim().to_string();
                },
                reset: Some(|view, s, window, cx| view.set_shell(&s.shell, window, cx)),
            }),
        },
    ],
};

fn draw_shell(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let chosen = view.shell.read(cx).value();
    let buttons = std::iter::once(("", "System"))
        .chain(view.shells.iter().map(|name| (*name, *name)))
        .fold(div().flex().flex_wrap().gap_2(), |row, (value, label)| {
            row.child(
                Button::new(SharedString::from(format!("shell-{label}")))
                    .label(label)
                    .selected(chosen.trim() == value)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_shell(value, window, cx);
                    })),
            )
        });
    div()
        .flex()
        .flex_col()
        .gap(space::XS)
        .child(buttons)
        .child(Input::new(&view.shell))
}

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
