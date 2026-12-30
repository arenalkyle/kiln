//! The second CLI that reviews changes.

use gpui::{Context, Div, Entity, SharedString, Window, div, prelude::*, px};
use gpui_component::Selectable;
use gpui_component::button::Button;
use gpui_component::input::{Input, InputState};
use kiln_core::{ReviewerCli, Settings};

use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Section, Setting};

pub(in crate::settings_view) struct State {
    pub(in crate::settings_view) reviewer_command: Entity<InputState>,
    pub(in crate::settings_view) review_timeout: Entity<InputState>,
    reviewer: ReviewerCli,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        let reviewer_command_value = s.reviewer_command.clone().unwrap_or_default();
        let timeout_value = s.review_timeout_secs.to_string();
        Self {
            reviewer_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(reviewer_command_value)
                    .placeholder("Default: the built-in command of the chosen reviewer")
            }),
            review_timeout: cx.new(|cx| InputState::new(window, cx).default_value(timeout_value)),
            reviewer: s.reviewer_cli,
        }
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Reviewer",
    rows: &[
        Setting {
            key: "reviewer_cli",
            name: "Reviewer CLI",
            description: "The second CLI that reviews changes.",
            default: "none",
            control: Some(Control {
                labelled: false,
                draw: draw_cli,
                store: |view, s, _, _| s.reviewer_cli = view.reviewer.reviewer,
                reset: Some(|view, s, _, cx| {
                    view.reviewer.reviewer = s.reviewer_cli;
                    cx.notify();
                }),
            }),
        },
        Setting {
            key: "reviewer_command",
            name: "Reviewer command",
            description: "Optional override. Placeholders: {prompt_file} {schema_file} \
                          {output_file} {cwd} {prompt_dir}.",
            default: "The built-in command",
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| div().child(Input::new(&view.reviewer.reviewer_command)),
                store: |view, s, _, cx| {
                    let command = view
                        .reviewer
                        .reviewer_command
                        .read(cx)
                        .value()
                        .trim()
                        .to_string();
                    s.reviewer_command = (!command.is_empty()).then_some(command);
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.reviewer_command.clone().unwrap_or_default();
                    view.reviewer
                        .reviewer_command
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
        Setting {
            key: "review_timeout_secs",
            name: "Review timeout (seconds)",
            description: "A review that runs longer than this is stopped and recorded as failed.",
            default: "600",
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| {
                    div()
                        .w(px(120.0))
                        .child(Input::new(&view.reviewer.review_timeout))
                },
                store: |view, s, errors, cx| match view
                    .reviewer
                    .review_timeout
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u64>()
                {
                    Ok(n) if n >= 1 => s.review_timeout_secs = n,
                    _ => {
                        errors.insert(
                            "review_timeout_secs".into(),
                            "Enter a whole number of seconds, 1 or more".into(),
                        );
                    }
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.review_timeout_secs.to_string();
                    view.reviewer
                        .review_timeout
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
    ],
};

fn draw_cli(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    [
        (ReviewerCli::Codex, "codex"),
        (ReviewerCli::Copilot, "copilot"),
        (ReviewerCli::None, "none"),
    ]
    .into_iter()
    .fold(div().flex().gap_2(), |row, (value, label)| {
        row.child(
            Button::new(SharedString::from(format!("reviewer-{label}")))
                .label(label)
                .selected(view.reviewer.reviewer == value)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reviewer.reviewer = value;
                    cx.notify();
                })),
        )
    })
}
