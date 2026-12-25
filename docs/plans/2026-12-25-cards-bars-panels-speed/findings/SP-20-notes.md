# SP-20 notes

- Names: `TerminalArea::account_names()` (first account first), recomputed in `set_context`, `note_status_email` and after a poll. Elsewhere use core `accounts::account_names(settings, status_email, profile)`.
- `start_box::account_label(names, further, id)` returns (name, email) and "A removed account" for an unknown id. `FIRST_NAME` and `account_name` are gone.
- A login check must call `TerminalArea::note_status_email` (start box and Settings do).
- Under `cfg(test)` only the first account given to `set_first_account` has its `.claude.json` read.
- The first account row in Settings has a name input, so that page has one more tab stop (SP-22).
- `account_limits` and `usage_panel::by_account` now take the names (SP-32).
