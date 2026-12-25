# SP-35 notes

- `kit::agents_in_use(&KitFor)` gives the four agents as `AgentUse { name, whose, path }`; `taken_names` (with whose and file) is shared with `write`. `KitFor::workspace` is not read by it.
- Settings finds them once, in `watch_sessions` (`SettingsView::find_agents`, `sections/claude.rs`), off the UI thread.
- `watch_sessions` now takes the terminal area's first account, so a test's `TerminalArea::set_first_account` reaches the page.
- A Session whose account is no longer in Settings shows the first account's agents.
- The `agents` row is not a `Settings` key: `every_key_of_settings_has_one_row` leaves it out. Its preview default reads "Kiln's".
- No test covers the focused Session's folder and account; only the Workspace root with the first account.
