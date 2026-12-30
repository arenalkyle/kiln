//! Status bar items.

use gpui::{Context, Div, SharedString, Window, div, prelude::*};
use gpui_component::Disableable;
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use kiln_core::Settings;
use kiln_core::settings::{STATUS_BAR_TEXT_MAX, STATUS_BAR_TEXT_MIN};

use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Section, Setting};
use crate::status_bar_model::{ITEMS, is_shown};
use crate::tokens::{HIT_TARGET, space};
use crate::ui::value_box;

/// `hidden` in the order of the page, names this build does not know last, so that switching an
/// item off and on again is no change.
pub(in crate::settings_view) fn in_order(mut hidden: Vec<String>) -> Vec<String> {
    hidden.sort_by_key(|h| {
        ITEMS
            .iter()
            .position(|(name, _)| name == h)
            .unwrap_or(ITEMS.len())
    });
    hidden.dedup();
    hidden
}

pub(in crate::settings_view) struct State {
    /// The status bar items switched off, in the order of the page.
    pub(in crate::settings_view) status_hidden: Vec<String>,
    status_text: u32,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        _: &mut Window,
        _: &mut Context<SettingsView>,
    ) -> Self {
        Self {
            status_hidden: in_order(s.status_bar_hidden.clone()),
            status_text: s.status_bar_text,
        }
    }
}

impl SettingsView {
    pub fn set_status_item(&mut self, name: &str, shown: bool, cx: &mut Context<Self>) {
        self.status_bar.status_hidden.retain(|h| h != name);
        if !shown {
            self.status_bar.status_hidden.push(name.to_string());
        }
        self.status_bar.status_hidden =
            in_order(std::mem::take(&mut self.status_bar.status_hidden));
        cx.notify();
    }

    pub(crate) fn take_status_text(&mut self, size: u32, cx: &mut Context<Self>) {
        self.status_bar.status_text = size;
        self.settings.status_bar_text = size;
        self.baseline.status_bar_text = size;
        cx.notify();
    }

    #[cfg(test)]
    pub fn take_status_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.step_status_text(delta, cx);
    }

    fn step_status_text(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.status_bar.status_text = self
            .status_bar
            .status_text
            .saturating_add_signed(delta)
            .clamp(STATUS_BAR_TEXT_MIN, STATUS_BAR_TEXT_MAX);
        cx.notify();
    }
}

fn draw_text_size(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    div()
        .flex()
        .items_center()
        .child(
            Button::new("status-text-smaller")
                .label("\u{2212}")
                .disabled(view.status_bar.status_text <= STATUS_BAR_TEXT_MIN)
                .on_click(cx.listener(|this, _, _, cx| this.step_status_text(-1, cx))),
        )
        .child(value_box(format!("{} px", view.status_bar.status_text), cx).ml(space::XS))
        .child(
            Button::new("status-text-larger")
                .label("+")
                .ml(space::XS)
                .disabled(view.status_bar.status_text >= STATUS_BAR_TEXT_MAX)
                .on_click(cx.listener(|this, _, _, cx| this.step_status_text(1, cx))),
        )
}

fn draw_items(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    ITEMS
        .into_iter()
        .fold(div().flex().flex_col(), |list, (name, label)| {
            list.child(
                Checkbox::new(SharedString::from(format!("status-item-{name}")))
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label(label)
                    .checked(is_shown(&view.status_bar.status_hidden, name))
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        this.set_status_item(name, *on, cx);
                    })),
            )
        })
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Status bar",
    rows: &[
        Setting {
            key: "status_bar_hidden",
            name: "Status bar items",
            description: "What the status bar shows. What needs you and the Cards button always show.",
            default: "All shown",
            control: Some(Control {
                labelled: false,
                draw: draw_items,
                store: |view, s, _, _| s.status_bar_hidden = view.status_bar.status_hidden.clone(),
                reset: Some(|view, s, _, cx| {
                    view.status_bar.status_hidden = s.status_bar_hidden.clone();
                    cx.notify();
                }),
            }),
        },
        Setting {
            key: "status_bar_text",
            name: "Status bar text size",
            description: "The size of the status bar's text, 11 to 18 px. Dragging the top edge of \
                          the bar sets it too.",
            default: "12 px",
            control: Some(Control {
                labelled: false,
                draw: draw_text_size,
                store: |view, s, _, _| s.status_bar_text = view.status_bar.status_text,
                reset: Some(|view, s, _, cx| {
                    view.status_bar.status_text = s.status_bar_text;
                    cx.notify();
                }),
            }),
        },
    ],
};
