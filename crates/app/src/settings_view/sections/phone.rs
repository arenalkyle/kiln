//! The phone. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Phone",
    rows: &[Setting::hidden(
        "phone",
        "Phone",
        "Access from a phone.",
        "Off",
        Part::Text,
    )],
};
