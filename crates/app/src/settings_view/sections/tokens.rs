//! Spending fewer tokens. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Tokens",
    rows: &[
        Setting::hidden(
            "trim_output",
            "Trim long output",
            "Shorten long command output before Claude reads it.",
            "On",
            Part::Terminal,
        ),
        Setting::hidden(
            "trim_output_chars",
            "Trimmed length",
            "The length output is shortened to, in characters.",
            "8000",
            Part::Text,
        ),
        Setting::hidden(
            "fresh_suggest_tokens",
            "Suggest a fresh Session at",
            "A context over this many tokens makes Kiln suggest a fresh Session.",
            "200000",
            Part::StatusBar,
        ),
        Setting::hidden(
            "fresh_suggest_models",
            "Suggest by model",
            "The same limit for single models.",
            "None",
            Part::Text,
        ),
        Setting::hidden(
            "models",
            "Models",
            "The model for each kind of job.",
            "Default models",
            Part::Text,
        ),
    ],
};
