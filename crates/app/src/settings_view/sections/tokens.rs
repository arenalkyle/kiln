//! Spending fewer tokens: trimming, when a fresh Session is suggested and the model per job.

use std::collections::BTreeMap;

use gpui::{AppContext as _, Context, Div, Entity, Window, div, prelude::*, px};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use kiln_core::Settings;
use kiln_core::settings::{FRESH_SUGGEST_TOKENS_RANGE, Models, TRIM_OUTPUT_CHARS_RANGE};

use crate::settings_view::registry::{Control, Part, Section, Setting};
use crate::settings_view::{SettingsView, switch};
use crate::tokens::space;

/// What the section's controls hold.
pub(in crate::settings_view) struct State {
    trim: bool,
    chars: Entity<InputState>,
    limit: Entity<InputState>,
    /// One `model = tokens` per line.
    by_model: Entity<TextareaState>,
    /// In the order of [`JOBS`].
    jobs: [Entity<InputState>; 6],
}

const JOBS: [&str; 6] = ["Search", "Run", "Build", "Review", "Hard", "Retro"];

fn jobs(m: &Models) -> [&str; 6] {
    [&m.search, &m.run, &m.build, &m.review, &m.hard, &m.retro]
}

impl SettingsView {
    /// Takes up models chosen beside the page, in the boxes the page has not edited.
    pub(in crate::settings_view) fn take_models(
        &mut self,
        current: &Models,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let boxes = self.tokens.jobs.iter().zip(jobs(&self.baseline.models));
        for ((input, was), now) in boxes.zip(jobs(current)) {
            if input.read(cx).value().trim() == was {
                let now = now.to_owned();
                input.update(cx, |i, cx| i.set_value(now, window, cx));
            }
        }
        self.settings.models = current.clone();
        self.baseline.models = current.clone();
    }
}

fn lines(models: &BTreeMap<String, u64>) -> String {
    let lines: Vec<String> = models.iter().map(|(m, n)| format!("{m} = {n}")).collect();
    lines.join("\n")
}

fn parse_lines(text: &str) -> Option<BTreeMap<String, u64>> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let (model, tokens) = line.split_once('=')?;
            let tokens = tokens.trim().parse().ok()?;
            let ok = !model.trim().is_empty() && FRESH_SUGGEST_TOKENS_RANGE.contains(&tokens);
            ok.then(|| (model.trim().to_owned(), tokens))
        })
        .collect()
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        let by_model = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .default_value(lines(&s.fresh_suggest_models))
        });
        cx.observe(&by_model, |_, _, cx| cx.notify()).detach();
        let mut input = |value: String| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            input
        };
        Self {
            trim: s.trim_output,
            chars: input(s.trim_output_chars.to_string()),
            limit: input(s.fresh_suggest_tokens.to_string()),
            by_model,
            jobs: jobs(&s.models).map(|m| input(m.to_owned())),
        }
    }
}

fn set(input: &Entity<InputState>, value: String, window: &mut Window, cx: &mut gpui::App) {
    input.update(cx, |i, cx| i.set_value(value, window, cx));
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Tokens",
    rows: &[
        Setting {
            key: "trim_output",
            name: "Trim long output",
            description: "Shorten long command output before Claude reads it.",
            default: "On",
            changes: Part::Terminal,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(row, view.tokens.trim, true, cx, |this, on, cx| {
                        this.tokens.trim = on;
                        cx.notify();
                    })
                },
                store: |view, s, _, _| s.trim_output = view.tokens.trim,
                reset: Some(|view, s, _, cx| {
                    view.tokens.trim = s.trim_output;
                    cx.notify();
                }),
            }),
        },
        Setting {
            key: "trim_output_chars",
            name: "Trimmed length",
            description: "The length output is shortened to, in characters.",
            default: "8000",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| {
                    div()
                        .w(px(160.0))
                        .max_w_full()
                        .child(Input::new(&view.tokens.chars))
                },
                store: |view, s, errors, cx| match view.tokens.chars.read(cx).value().trim().parse()
                {
                    Ok(n) if TRIM_OUTPUT_CHARS_RANGE.contains(&n) => s.trim_output_chars = n,
                    _ => {
                        errors.insert(
                            "trim_output_chars".into(),
                            "Enter a number from 1000 to 1000000".into(),
                        );
                    }
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.trim_output_chars.to_string();
                    set(&view.tokens.chars, value, window, cx);
                }),
            }),
        },
        Setting {
            key: "fresh_suggest_tokens",
            name: "Suggest a fresh Session at",
            description: "A context over this many tokens makes Kiln suggest a fresh Session.",
            default: "200000",
            changes: Part::StatusBar,
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| {
                    div()
                        .w(px(160.0))
                        .max_w_full()
                        .child(Input::new(&view.tokens.limit))
                },
                store: |view, s, errors, cx| match view.tokens.limit.read(cx).value().trim().parse()
                {
                    Ok(n) if FRESH_SUGGEST_TOKENS_RANGE.contains(&n) => s.fresh_suggest_tokens = n,
                    _ => {
                        errors.insert(
                            "fresh_suggest_tokens".into(),
                            "Enter a number from 10000 to 10000000".into(),
                        );
                    }
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.fresh_suggest_tokens.to_string();
                    set(&view.tokens.limit, value, window, cx);
                }),
            }),
        },
        Setting {
            key: "fresh_suggest_models",
            name: "Suggest by model",
            description: "The same limit for single models, one per line: claude-opus-5-6 = \
                          400000.",
            default: "None",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| div().child(Textarea::new(&view.tokens.by_model)),
                store: |view, s, errors, cx| match parse_lines(
                    &view.tokens.by_model.read(cx).value(),
                ) {
                    Some(models) => s.fresh_suggest_models = models,
                    None => {
                        errors.insert(
                            "fresh_suggest_models".into(),
                            "Each line is a model, = and a number from 10000 to 10000000".into(),
                        );
                    }
                },
                reset: Some(|view, s, window, cx| {
                    let value = lines(&s.fresh_suggest_models);
                    view.tokens
                        .by_model
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
        Setting {
            key: "models",
            name: "Models",
            description: "The model for each kind of job.",
            default: "Default models",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: draw_models,
                store: |view, s, errors, cx| {
                    let [search, run, build, review, hard, retro] = view
                        .tokens
                        .jobs
                        .each_ref()
                        .map(|i| i.read(cx).value().trim().to_owned());
                    if [&search, &run, &build, &review, &hard, &retro]
                        .iter()
                        .any(|m| m.is_empty())
                    {
                        errors.insert("models".into(), "Name a model for every job".into());
                        return;
                    }
                    s.models = Models {
                        search,
                        run,
                        build,
                        review,
                        hard,
                        retro,
                        extra: s.models.extra.clone(),
                    };
                },
                reset: Some(|view, s, window, cx| {
                    for (input, value) in view.tokens.jobs.iter().zip(jobs(&s.models)) {
                        set(input, value.to_owned(), window, cx);
                    }
                }),
            }),
        },
    ],
};

fn draw_models(view: &SettingsView, _: &Setting, _: &mut Context<SettingsView>) -> Div {
    JOBS.iter().zip(&view.tokens.jobs).fold(
        div().flex().flex_col().gap(space::XS),
        |column, (job, input)| {
            column.child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .child(div().w(px(80.0)).child(*job))
                    .child(div().flex_1().child(Input::new(input))),
            )
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_limits_are_read_a_line_each() {
        let read = parse_lines("\n claude-opus-5-6 = 400000 \n").unwrap();
        assert_eq!(lines(&read), "claude-opus-5-6 = 400000");
        assert_eq!(parse_lines("opus"), None);
        assert_eq!(parse_lines("opus = 5"), None);
        assert_eq!(parse_lines(" = 400000"), None);
    }
}
