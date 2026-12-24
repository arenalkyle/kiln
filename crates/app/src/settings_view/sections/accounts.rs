//! Claude accounts. Not shown yet.

use crate::settings_view::registry::{Part, Section, Setting};

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Accounts",
    rows: &[
        Setting::hidden(
            "accounts",
            "Claude accounts",
            "Claude accounts besides the one of ~/.claude.",
            "None",
            Part::Text,
        ),
        Setting::hidden(
            "folder_accounts",
            "Accounts by folder",
            "The account last used in each folder.",
            "None",
            Part::Text,
        ),
    ],
};
