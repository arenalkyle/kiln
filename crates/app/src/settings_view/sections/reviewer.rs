//! The second CLI that reviews changes.

use gpui::{App, Context, Div, SharedString, div, prelude::*, px};
use gpui_component::Selectable;
use gpui_component::button::Button;
use gpui_component::input::Input;
use kiln_core::{ReviewerCli, Settings};

use crate::settings_view::{SettingsView, Slot};
use crate::ui::field;

pub(super) fn render(view: &SettingsView, cx: &mut Context<SettingsView>) -> Vec<(Slot, Div)> {
    let reviewer_btns = [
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
    });

    vec![
        (
            Slot::ReviewerCli,
            field("Reviewer CLI", reviewer_btns, None, None, cx),
        ),
        (
            Slot::ReviewerCommand,
            field(
                "Reviewer command",
                Input::new(&view.reviewer_command),
                Some(
                    "Optional override. Placeholders: {prompt_file} {schema_file} {output_file} {cwd} {prompt_dir}.",
                ),
                None,
                cx,
            ),
        ),
        (
            Slot::ReviewTimeout,
            field(
                "Review timeout (seconds)",
                div().w(px(120.0)).child(Input::new(&view.review_timeout)),
                None,
                view.err("review_timeout_secs"),
                cx,
            ),
        ),
    ]
}

pub(super) fn apply(view: &mut SettingsView, s: &mut Settings, cx: &App) {
    s.reviewer_cli = view.reviewer;
    let command = view.reviewer_command.read(cx).value().trim().to_string();
    s.reviewer_command = (!command.is_empty()).then_some(command);
    match view.review_timeout.read(cx).value().trim().parse::<u64>() {
        Ok(n) if n >= 1 => s.review_timeout_secs = n,
        _ => {
            view.errors.insert(
                "review_timeout_secs".into(),
                "Enter a whole number of seconds, 1 or more".into(),
            );
        }
    }
}
