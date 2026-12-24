//! The sections of the Settings page, each with the table of its rows.

pub(super) mod accounts;
pub(super) mod claude;
pub(super) mod general;
pub(super) mod ghosts;
pub(super) mod layout;
pub(super) mod notifications;
pub(super) mod phone;
pub(super) mod retro;
pub(super) mod reviewer;
pub(super) mod shortcuts;
pub(super) mod status_bar;
pub(super) mod terminal;
pub(super) mod tickets;
pub(super) mod tokens;

pub(super) use claude::REPOS;
