//! Spending fewer tokens. Not shown yet.

use gpui::{App, Context, Div};
use kiln_core::Settings;

use crate::settings_view::{SettingsView, Slot};

pub(super) fn render(_view: &SettingsView, _cx: &mut Context<SettingsView>) -> Vec<(Slot, Div)> {
    Vec::new()
}

pub(super) fn apply(_view: &mut SettingsView, _s: &mut Settings, _cx: &App) {}
