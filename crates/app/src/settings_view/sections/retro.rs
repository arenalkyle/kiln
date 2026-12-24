//! The retro. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Retro",
    rows: &[Setting::hidden(
        "retro",
        "Retro",
        "What Kiln learns from ended Sessions.",
        "Default retro",
        Part::Card,
    )],
};
