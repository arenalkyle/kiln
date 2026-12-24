//! Panel sides. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Layout",
    rows: &[
        Setting::hidden(
            "theme",
            "Theme",
            "The colours of the window.",
            "System",
            Part::Text,
        ),
        Setting::hidden(
            "panel_sides",
            "Panel sides",
            "The side of the window each panel is on.",
            "Default sides",
            Part::Sidebar,
        ),
        Setting::hidden(
            "pinned_folders",
            "Pinned folders",
            "Folders kept at the top of the start box.",
            "None",
            Part::Text,
        ),
    ],
};
