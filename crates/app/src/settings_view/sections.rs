//! The groups of rows of the Settings page, each with one `render` and one `apply`.

use gpui::{App, Context, Div};
use kiln_core::Settings;

use super::SettingsView;

mod accounts;
mod claude;
mod general;
mod ghosts;
mod layout;
mod notifications;
mod phone;
mod retro;
mod reviewer;
mod shortcuts;
mod status_bar;
mod terminal;
mod tickets;
mod tokens;

pub(super) use claude::REPOS;

/// Every section's rows, in the order of the page.
pub(super) fn render(view: &SettingsView, cx: &mut Context<SettingsView>) -> Vec<Div> {
    let mut rows = Vec::new();
    rows.extend(general::render(view, cx));
    rows.extend(claude::render(view, cx));
    rows.extend(terminal::render(view, cx));
    rows.extend(notifications::render(view, cx));
    rows.extend(tickets::render(view, cx));
    rows.extend(reviewer::render(view, cx));
    rows.extend(accounts::render(view, cx));
    rows.extend(layout::render(view, cx));
    rows.extend(shortcuts::render(view, cx));
    rows.extend(status_bar::render(view, cx));
    rows.extend(tokens::render(view, cx));
    rows.extend(ghosts::render(view, cx));
    rows.extend(retro::render(view, cx));
    rows.extend(phone::render(view, cx));
    rows.sort_by_key(|(slot, _)| *slot);
    rows.into_iter().map(|(_, row)| row).collect()
}

/// Writes what every section shows into `s`, noting what cannot be taken.
pub(super) fn apply(view: &mut SettingsView, s: &mut Settings, cx: &App) {
    general::apply(view, s, cx);
    claude::apply(view, s, cx);
    terminal::apply(view, s, cx);
    notifications::apply(view, s, cx);
    tickets::apply(view, s, cx);
    reviewer::apply(view, s, cx);
    accounts::apply(view, s, cx);
    layout::apply(view, s, cx);
    shortcuts::apply(view, s, cx);
    status_bar::apply(view, s, cx);
    tokens::apply(view, s, cx);
    ghosts::apply(view, s, cx);
    retro::apply(view, s, cx);
    phone::apply(view, s, cx);
}
