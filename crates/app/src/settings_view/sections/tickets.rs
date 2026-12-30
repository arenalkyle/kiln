//! Tickets, their result cards and external ticket prefixes.

use gpui::{App, Context, Div, Entity, SharedString, Window, div, prelude::*, px};
use gpui_component::button::Button;
use gpui_component::button::ButtonVariants;
use gpui_component::input::{Input, InputState};
use kiln_core::validate::{check_external_prefixes, parse_retention_days};
use kiln_core::{ExternalPrefix, Settings};

use crate::settings_view::registry::{Control, Errors, Section, Setting};
use crate::settings_view::{PrefixRow, SettingsView, switch};
use crate::tokens::space;
use crate::ui::error_text;

pub(in crate::settings_view) struct State {
    pub(in crate::settings_view) retention: Entity<InputState>,
    pub(in crate::settings_view) result_cards: bool,
    tickets_enabled: bool,
    rows: Vec<PrefixRow>,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        let days = s.done_retention_days.to_string();
        Self {
            retention: cx.new(|cx| InputState::new(window, cx).default_value(days)),
            result_cards: s.result_cards,
            tickets_enabled: s.tickets_enabled,
            rows: Vec::new(),
        }
    }
}

impl SettingsView {
    pub(in crate::settings_view) fn add_prefix_rows(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for p in self.settings.external_prefixes.clone() {
            self.add_row(&p.prefix, &p.url_template, window, cx);
        }
    }

    pub fn set_result_cards(&mut self, on: bool, cx: &mut Context<Self>) {
        self.tickets.result_cards = on;
        cx.notify();
    }

    pub fn set_tickets_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.tickets.tickets_enabled = on;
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
        let row = PrefixRow {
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
        };
        Self::watch(&row.prefix, cx);
        Self::watch(&row.template, cx);
        self.tickets.rows.push(row);
        cx.notify();
    }

    fn remove_row(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.tickets.rows.len() {
            self.tickets.rows.remove(i);
        }
        self.errors.clear();
        cx.notify();
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Tickets",
    rows: &[
        Setting {
            key: "tickets_enabled",
            name: "Show Tickets",
            description: "Adds the Ticket sidebar, Ticket chips and cards and Working Docs. Ticket \
                          files are kept either way.",
            default: "Off",
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(
                        row,
                        view.tickets.tickets_enabled,
                        true,
                        cx,
                        SettingsView::set_tickets_enabled,
                    )
                },
                store: |view, s, _, _| s.tickets_enabled = view.tickets.tickets_enabled,
                reset: Some(|view, s, _, cx| view.set_tickets_enabled(s.tickets_enabled, cx)),
            }),
        },
        Setting {
            key: "done_retention_days",
            name: "Keep done Tickets (days)",
            description: "Done Tickets leave the list after this many days.",
            default: "30",
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| {
                    div()
                        .w(px(120.0))
                        .child(Input::new(&view.tickets.retention))
                },
                store: |view, s, errors, cx| match parse_retention_days(
                    &view.tickets.retention.read(cx).value(),
                ) {
                    Ok(n) => s.done_retention_days = n,
                    Err(e) => {
                        errors.insert(e.field.into(), e.message);
                    }
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.done_retention_days.to_string();
                    view.tickets
                        .retention
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
        Setting {
            key: "result_cards",
            name: "Cards for finished Sessions",
            description: "Cards are raised when work is done.",
            default: "On",
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(
                        row,
                        view.tickets.result_cards,
                        true,
                        cx,
                        SettingsView::set_result_cards,
                    )
                },
                store: |view, s, _, _| s.result_cards = view.tickets.result_cards,
                reset: Some(|view, s, _, cx| {
                    view.set_result_cards(s.result_cards, cx);
                }),
            }),
        },
        Setting {
            key: "external_prefixes",
            name: "External ticket prefixes",
            description: "Prefix like UX and a URL template containing {id}.",
            default: "None",
            control: Some(Control {
                labelled: false,
                draw: draw_prefixes,
                store: store_prefixes,
                reset: Some(|view, s, window, cx| {
                    view.tickets.rows.clear();
                    for p in &s.external_prefixes {
                        view.add_row(&p.prefix, &p.url_template, window, cx);
                    }
                    cx.notify();
                }),
            }),
        },
    ],
};

fn draw_prefixes(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let mut rows = div().flex().flex_col().gap_2();
    for (i, row) in view.tickets.rows.iter().enumerate() {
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
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.keep_row_focus("external_prefixes", window, cx);
                            this.remove_row(i, cx);
                        })),
                ),
        );
        for key in [format!("prefix:{i}"), format!("url:{i}")] {
            if let Some(e) = view.err(&key) {
                r = r.child(error_text(e, cx));
            }
        }
        rows = rows.child(r);
    }

    rows.child(
        div().child(
            Button::new("add-row")
                .label("Add prefix")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.add_row("", "", window, cx);
                })),
        ),
    )
}

fn store_prefixes(view: &SettingsView, s: &mut Settings, errors: &mut Errors, cx: &App) {
    let rows: Vec<ExternalPrefix> = view
        .tickets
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
        errors.insert(key, e.message);
    }
    s.external_prefixes = kept_rows;
}
