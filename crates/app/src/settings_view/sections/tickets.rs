//! Tickets, their result cards and external ticket prefixes.

use gpui::{App, Context, Div, SharedString, Window, div, prelude::*, px};
use gpui_component::button::Button;
use gpui_component::button::ButtonVariants;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState};
use kiln_core::validate::{check_external_prefixes, parse_retention_days};
use kiln_core::{ExternalPrefix, Settings};

use crate::settings_view::{Row, SettingsView, Slot};
use crate::tokens::{HIT_TARGET, space};
use crate::ui::{error_text, field};

impl SettingsView {
    pub fn set_scratch_result_cards(&mut self, on: bool, cx: &mut Context<Self>) {
        self.scratch_result_cards = on;
        cx.notify();
    }

    pub fn set_tickets_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.tickets_enabled = on;
        cx.notify();
    }

    pub fn add_row(
        &mut self,
        prefix: &str,
        template: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (p, t) = (prefix.to_string(), template.to_string());
        self.rows.push(Row {
            prefix: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(p)
                    .placeholder("UX")
            }),
            template: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(t)
                    .placeholder("https://linear.app/acme/issue/{id}")
            }),
        });
        cx.notify();
    }

    fn remove_row(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.rows.len() {
            self.rows.remove(i);
        }
        self.errors.clear();
        cx.notify();
    }
}

pub(super) fn render(view: &SettingsView, cx: &mut Context<SettingsView>) -> Vec<(Slot, Div)> {
    let mut rows = div().flex().flex_col().gap_2();
    for (i, row) in view.rows.iter().enumerate() {
        let mut r = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .gap_2()
                .items_center()
                .child(div().w(px(110.0)).child(Input::new(&row.prefix)))
                .child(div().flex_1().child(Input::new(&row.template)))
                .child(
                    Button::new(SharedString::from(format!("remove-{i}")))
                        .ghost()
                        .ml(space::DESTRUCTIVE)
                        .label("Remove")
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_row(i, cx))),
                ),
        );
        for key in [format!("prefix:{i}"), format!("url:{i}")] {
            if let Some(e) = view.err(&key) {
                r = r.child(error_text(e, cx));
            }
        }
        rows = rows.child(r);
    }

    vec![
        (
            Slot::Tickets,
            field(
                "Tickets",
                Checkbox::new("tickets-enabled")
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label("Show Tickets")
                    .checked(view.tickets_enabled)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_tickets_enabled(*checked, cx);
                    })),
                Some(
                    "Adds the Ticket sidebar, Ticket chips and cards and Working Docs. Ticket files are kept either way.",
                ),
                None,
                cx,
            ),
        ),
        (
            Slot::Retention,
            field(
                "Keep done Tickets (days)",
                div().w(px(120.0)).child(Input::new(&view.retention)),
                None,
                view.err("done_retention_days"),
                cx,
            ),
        ),
        (
            Slot::ScratchCards,
            field(
                "Scratch result cards",
                Checkbox::new("scratch-result-cards")
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label("Raise a result card when a Scratch Session ends")
                    .checked(view.scratch_result_cards)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_scratch_result_cards(*checked, cx);
                    })),
                Some("Ticket Sessions follow the \"Result cards\" toggle in the Ticket detail."),
                None,
                cx,
            ),
        ),
        (
            Slot::Prefixes,
            field(
                "External ticket prefixes",
                rows,
                Some("Prefix like UX and a URL template containing {id}."),
                None,
                cx,
            ),
        ),
        (
            Slot::AddPrefix,
            div().child(
                Button::new("add-row")
                    .label("Add prefix")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_row("", "", window, cx);
                    })),
            ),
        ),
    ]
}

pub(super) fn apply(view: &mut SettingsView, s: &mut Settings, cx: &App) {
    s.scratch_result_cards = view.scratch_result_cards;
    s.tickets_enabled = view.tickets_enabled;
    match parse_retention_days(&view.retention.read(cx).value()) {
        Ok(n) => s.done_retention_days = n,
        Err(e) => {
            view.errors.insert(e.field.into(), e.message);
        }
    }
    let rows: Vec<ExternalPrefix> = view
        .rows
        .iter()
        .map(|r| ExternalPrefix {
            prefix: r.prefix.read(cx).value().trim().to_string(),
            url_template: r.template.read(cx).value().trim().to_string(),
        })
        .collect();
    let blank: Vec<bool> = rows
        .iter()
        .map(|r| r.prefix.is_empty() && r.url_template.is_empty())
        .collect();
    let kept: Vec<(usize, ExternalPrefix)> = rows
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !blank[*i])
        .collect();
    let kept_rows: Vec<ExternalPrefix> = kept.iter().map(|(_, r)| r.clone()).collect();
    for (k, e) in check_external_prefixes(&kept_rows) {
        let i = kept[k].0;
        let key = if e.field == "external_prefix" {
            format!("prefix:{i}")
        } else {
            format!("url:{i}")
        };
        view.errors.insert(key, e.message);
    }
    s.external_prefixes = kept_rows;
}
