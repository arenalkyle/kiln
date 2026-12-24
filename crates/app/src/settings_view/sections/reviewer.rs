//! The second CLI that reviews changes.

use gpui::{Context, Div, SharedString, div, prelude::*, px};
use gpui_component::Selectable;
use gpui_component::button::Button;
use gpui_component::input::Input;
use kiln_core::ReviewerCli;

use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Reviewer",
    rows: &[
        Setting {
            key: "reviewer_cli",
            name: "Reviewer CLI",
            description: "The second CLI that reviews changes.",
            default: "none",
            changes: Part::Card,
            control: Some(Control {
                labelled: false,
                draw: draw_cli,
                store: |view, s, _, _| s.reviewer_cli = view.reviewer,
                reset: Some(|view, s, _, cx| {
                    view.reviewer = s.reviewer_cli;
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
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| div().child(Input::new(&view.reviewer_command)),
                store: |view, s, _, cx| {
                    let command = view.reviewer_command.read(cx).value().trim().to_string();
                    s.reviewer_command = (!command.is_empty()).then_some(command);
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.reviewer_command.clone().unwrap_or_default();
                    view.reviewer_command
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
        Setting {
            key: "review_timeout_secs",
            name: "Review timeout (seconds)",
            description: "A review that runs longer than this is stopped and recorded as failed.",
            default: "600",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| div().w(px(120.0)).child(Input::new(&view.review_timeout)),
                store: |view, s, errors, cx| match view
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
                    view.review_timeout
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
                .selected(view.reviewer == value)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reviewer = value;
                    cx.notify();
                })),
        )
    })
}
