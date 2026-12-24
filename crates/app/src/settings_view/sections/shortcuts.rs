//! Keys. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Shortcuts",
    rows: &[Setting::hidden(
        "shortcuts",
        "Shortcuts",
        "Keys you changed, by action.",
        "None",
        Part::Text,
    )],
};
