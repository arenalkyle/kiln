# Phase 52: Starting Sessions, usage by account

## 52.1 The start box (builder)
- Files: `crates/app/src/session_bar.rs`, new `crates/app/src/start_box.rs`, `crates/app/src/terminal_area/launch.rs`, new `crates/core/src/recent_folders.rs`, `e2e/start_box.rs` (new), `docs/UI.md`, `docs/USER_GUIDE.md`.
- **Left click** on Claude or Shell: starts at once in the focused terminal's folder and account. With no terminal, the last ones used.
- **Right click** (or the menu key, or a long press): a small box that grows out of the button:
  1. Folders: pinned first, then the 8 latest. One line each: last name part, muted path, the colour of its account. A pin icon keeps it or lets it go. **Browse…** opens the system's folder dialog, or a path field where there is none.
  2. Account, only with more than one: a dropdown with colour and name. Choosing a folder preselects the account last used in it, or in the nearest folder above it.
  3. **Start**. Enter starts, Up and Down move, typing filters the folders.
- Starting remembers folder and account (`[folder_accounts]`), and changes nothing for open Sessions.
- The account's colour is a 3 px edge on the Session's entry, and its name is in the tooltip, once there is more than one account.
- An account that is not signed in says so in the box, with a button that signs in.
- A folder that is gone is shown struck through and can be unpinned.
- Tests: nearest folder above; the filter; a second press while starting is ignored; keyboard only; one account shows no dropdown and no edge.
- Done when: a Session in another folder and account takes three clicks.

## 52.2 Usage by account (builder)
- Files: `crates/core/src/usage.rs`, `usage/limits.rs`, `crates/app/src/terminal_area/poll.rs`, `ticker.rs`, `status_bar_model.rs`, `usage_panel.rs`, `crates/cli/src/usage.rs`, `docs/FORMATS.md` ("Usage file").
- Limits, cost and tokens are kept per account; an account is found through the Session's record. `usage.json` gets a new version; the old one is read as the first account's.
- The status bar shows the focused Session's account: 5h, 7d, spend, cost and tokens, with the account's colour and name in front once there is more than one. A shell or file focused: the last account shown stays. Context stays the Session's.
- Today a reading of one account overwrites the other's. After this, a reading only changes its own account.
- The usage table has a part per account. `kiln usage` prints a part per account and takes `--account`; `--json` keeps its present fields as the total over all.
- The 80% warning (27.2) names the account, and counts each on its own.
- Tests: two accounts with alternating readings; the old file; a Session whose account was removed; one account looks as before.

Decisions (52.1):

- The order of use is `recent-folders.json` in local app data (`docs/FORMATS.md`); the list is filled up with Session folders and the Workspace root. `[folder_accounts]` keeps only the account, and only once there is more than one.
- A click with a shell in front that Kiln did not start in a further account starts in the first account.
- **Browse…** and the path field select the folder; **Start** starts it.
- A shell in a further account gets that account's `CLAUDE_CONFIG_DIR`, as 51.1 sets for Sessions.
- The first account has no colour, so its Sessions have no edge; the tooltip calls it "Your own login".
- The account dropdown opens inside the box, so that it keeps the keyboard.

Decisions (52.2):

- `--json`'s top-level `limits` are the first account's, as they cannot be added; `accounts` has each account's.
- `kiln usage --account first` names the first account.
- An account no longer in Settings is "A removed account" while it has figures.
- `kiln retro`, the Retro view's wait and the Ghost director keep going by the first account's limit.
