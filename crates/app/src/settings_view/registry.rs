//! The tables of every section, in the order of the page. A section file holds its own table; this
//! only collects them.

use std::collections::HashMap;

use gpui::{App, Context, Div, Window};
use kiln_core::Settings;

use super::SettingsView;
use super::sections::*;

/// What could not be taken from the page, by settings key.
pub(super) type Errors = HashMap<String, String>;

/// The part of the window a setting changes, for the previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    /// Nothing to see: the text says it all.
    Text,
    Sidebar,
    Terminal,
    SessionBar,
    StatusBar,
    Notification,
    Sound,
    Card,
}

/// Makes a control show the value of the given settings.
pub(super) type Reset = fn(&mut SettingsView, &Settings, &mut Window, &mut Context<SettingsView>);

/// How a setting is shown and taken back.
pub(super) struct Control {
    /// Whether the control carries the setting's name itself, as a check box does.
    pub labelled: bool,
    pub draw: fn(&SettingsView, &Setting, &mut Context<SettingsView>) -> Div,
    /// Writes what the control shows into the settings, noting what cannot be taken.
    pub store: fn(&SettingsView, &mut Settings, &mut Errors, &App),
    /// Makes the control show the value of these settings; `None` where there is no default to
    /// go back to.
    pub reset: Option<Reset>,
}

/// One key of [`Settings`].
pub(super) struct Setting {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub default: &'static str,
    /// Read by the previews.
    pub changes: Part,
    /// `None` while the page does not show the setting.
    pub control: Option<Control>,
}

impl Setting {
    /// A key the page does not show yet.
    pub const fn hidden(
        key: &'static str,
        name: &'static str,
        description: &'static str,
        default: &'static str,
        changes: Part,
    ) -> Self {
        Self {
            key,
            name,
            description,
            default,
            changes,
            control: None,
        }
    }

    /// Whether `query`, in lower case, is in the name, the description or the key.
    pub fn matches(&self, query: &str) -> bool {
        [self.name, self.description, self.key]
            .iter()
            .any(|text| text.to_lowercase().contains(query))
    }
}

pub(super) struct Section {
    pub title: &'static str,
    pub rows: &'static [Setting],
}

impl Section {
    /// The rows the page shows.
    pub fn shown(&self) -> impl Iterator<Item = (&'static Setting, &'static Control)> {
        let rows: &'static [Setting] = self.rows;
        rows.iter()
            .filter_map(|row| row.control.as_ref().map(|control| (row, control)))
    }
}

pub(super) const SECTIONS: [&Section; 14] = [
    &general::SECTION,
    &claude::SECTION,
    &terminal::SECTION,
    &status_bar::SECTION,
    &notifications::SECTION,
    &layout::SECTION,
    &shortcuts::SECTION,
    &tickets::SECTION,
    &reviewer::SECTION,
    &tokens::SECTION,
    &accounts::SECTION,
    &ghosts::SECTION,
    &retro::SECTION,
    &phone::SECTION,
];

/// Every shown row with its control, in the order of the page.
pub(super) fn shown() -> impl Iterator<Item = (&'static Setting, &'static Control)> {
    SECTIONS.iter().flat_map(|section| section.shown())
}

/// The key of the row that an error belongs to.
pub(super) fn row_of(error: &str) -> &str {
    if error.starts_with("hidden:") {
        "hidden_warnings"
    } else if error.starts_with("prefix:") || error.starts_with("url:") {
        "external_prefixes"
    } else {
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Destructures without `..`, so that a new field of `Settings` does not compile until it is
    /// listed here, and then fails the test until it has a row.
    macro_rules! keys {
        ($($field:ident),* $(,)?) => {{
            let Settings { $($field: _,)* rejected: _, extra: _ } = Settings::default();
            [$(stringify!($field)),*]
        }};
    }

    #[test]
    fn every_key_of_settings_has_one_row() {
        let keys = keys![
            workspace_path,
            tickets_enabled,
            id_prefix,
            agent_command,
            playwright_mcp_command,
            reviewer_cli,
            reviewer_command,
            review_timeout_secs,
            editor_command,
            done_retention_days,
            external_prefixes,
            notifications,
            notify_when_finished,
            claude_scrollback,
            idle_alert_minutes,
            keep_awake,
            sounds,
            sound_permission,
            sound_idle,
            sound_finished,
            muted,
            no_comment_repos,
            terminal_font_size,
            theme,
            shell,
            status_bar_hidden,
            shortcuts,
            panel_sides,
            top_bar,
            first_account_name,
            first_account_colour,
            first_account_removed,
            status_bar_text,
            result_cards,
            tree_pages,
            accounts,
            pinned_folders,
            folder_accounts,
            trim_output,
            trim_output_chars,
            fresh_suggest_tokens,
            fresh_suggest_models,
            models,
            ghosts,
            repos,
            retro,
            phone,
            hidden_warnings,
        ];
        let rows: Vec<&str> = SECTIONS
            .iter()
            .flat_map(|s| s.rows)
            .map(|r| r.key)
            .filter(|key| *key != "agents")
            .collect();
        for key in keys {
            assert_eq!(rows.iter().filter(|r| **r == key).count(), 1, "{key}");
        }
        assert_eq!(rows.len(), keys.len(), "a row without a key: {rows:?}");
    }

    #[test]
    fn search_looks_at_name_description_and_key() {
        let row = Setting::hidden("a_key", "The Name", "What it does", "Off", Part::Text);
        for query in ["a_key", "the name", "it does"] {
            assert!(row.matches(query), "{query}");
        }
        assert!(!row.matches("off"));
    }

    #[test]
    fn errors_of_prefix_rows_belong_to_the_list() {
        assert_eq!(row_of("url:3"), "external_prefixes");
        assert_eq!(row_of("prefix:0"), "external_prefixes");
        assert_eq!(row_of("agent_command"), "agent_command");
    }
}
