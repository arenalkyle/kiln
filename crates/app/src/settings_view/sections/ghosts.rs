//! Ghosts. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Ghosts",
    rows: &[
        Setting::hidden(
            "ghosts",
            "Ghosts",
            "Sessions that work without a terminal.",
            "Off",
            Part::Text,
        ),
        Setting::hidden(
            "repos",
            "Repositories",
            "What Kiln may do with the pull requests of each repository.",
            "None",
            Part::Text,
        ),
    ],
};
