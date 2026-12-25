//! Status bar items.

use gpui::{Context, Div, SharedString, div, prelude::*};
use gpui_component::checkbox::Checkbox;

use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Part, Section, Setting};
use crate::status_bar_model::{ITEMS, is_shown};
use crate::tokens::{HIT_TARGET, space};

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

impl SettingsView {
    pub fn set_status_item(&mut self, name: &str, shown: bool, cx: &mut Context<Self>) {
        self.status_hidden.retain(|h| h != name);
        if !shown {
            self.status_hidden.push(name.to_string());
        }
        self.status_hidden = in_order(std::mem::take(&mut self.status_hidden));
        cx.notify();
    }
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
                    .checked(is_shown(&view.status_hidden, name))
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
            changes: Part::StatusBar,
            control: Some(Control {
                labelled: false,
                draw: draw_items,
                store: |view, s, _, _| s.status_bar_hidden = view.status_hidden.clone(),
                reset: Some(|view, s, _, cx| {
                    view.status_hidden = s.status_bar_hidden.clone();
                    cx.notify();
                }),
            }),
        },
        Setting::hidden(
            "status_bar_text",
            "Status bar text size",
            "The size of the status bar's text, 11 to 18 px.",
            "12",
            Part::Text,
        ),
    ],
};
