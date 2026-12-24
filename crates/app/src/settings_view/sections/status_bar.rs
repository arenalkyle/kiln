//! Status bar items. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Status bar",
    rows: &[Setting::hidden(
        "status_bar_hidden",
        "Hidden status bar items",
        "Items of the status bar that are switched off.",
        "None",
        Part::StatusBar,
    )],
};
