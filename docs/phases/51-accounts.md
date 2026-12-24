# Phase 51: Claude accounts

[ADR-0019](../adr/0019-claude-accounts.md). Asked: sign in, no typing of paths; everything shared between accounts except the login, the conversations and the limits.

## 51.1 Accounts in core (builder)
- Files: new `crates/core/src/accounts.rs` and `accounts/share.rs`, `crates/core/src/session/launch.rs` (`StartOptions`, environment), `crates/core/src/session/mod.rs`, `crates/core/src/session/statusline.rs`, `docs/FORMATS.md`.
- An account is `id`, `name`, `colour` and a config folder. The first is the user's own (`CLAUDE_CONFIG_DIR` of Kiln's environment, else `~/.claude`) and is used as it is, never changed. Others live in `<local app data>/accounts/<id>`.
- `sign_in(dir)` runs `claude auth login` with `CLAUDE_CONFIG_DIR` set; Claude opens the browser. `status(dir)` reads `loggedIn` and `email` of `claude auth status --json`. `sign_out` runs `claude auth logout`. Kiln never reads, copies or stores a credential. The email is shown, and kept nowhere but in the name the user accepts.
- Sharing, checked before each start in another account:
  - Folders (`skills`, `agents`, `commands`, `plugins`, `rules`, `output-styles`): a link to the first account's: a junction on Windows (no administrator needed), a symlink elsewhere.
  - Files (`CLAUDE.md` and what it includes by relative path, `settings.json`, `keybindings.json`): copied from the first account when they differ from the last copy. Changed on both sides: the first account wins, the other is kept as `<name>.kiln-backup`, and a notice says so.
  - The `mcpServers` of the first account's `.claude.json`: written into the other's, all its other keys left alone. Not while a Claude runs in that account.
  - Never shared: credentials, `projects/`, history, the rest of `.claude.json`.
- `StartOptions::account`: sets `CLAUDE_CONFIG_DIR` in the terminal for all accounts but the first, so `claude` typed by hand in that shell uses it too. The Session record gets `account`; without it, the first.
- Cards, todos, Tickets and Scripts need nothing: they belong to the Workspace.
- Check first: two accounts at once on Windows and macOS (macOS keeps logins in the keychain: is the entry separate per config folder?); that Claude Code follows a junction for each folder; what `plugins` stores by absolute path. A folder that does not work as a link is copied like the files.
- Tests: links and copies on the three systems in temp folders; changed on both sides; a broken link; `.claude.json` keeps unknown keys; the first account's folder is byte for byte unchanged after every operation. A fake `claude` for sign-in.
- Done when: with a fake `claude`, two Sessions start with two config folders and see the same skill and the same `CLAUDE.md`.

## 51.2 The Accounts section (builder)
- Files: `settings_view/sections/accounts.rs`, new `crates/app/src/accounts_model.rs`, `e2e/accounts.rs` (new), `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
- One row per account: colour, name, email, plan, signed in or not. The present login is the first row, without setup.
- **Add account:** the browser opens, the row says "Waiting for the browser" with Cancel, then shows the email, which is the name until changed. Eight colours to choose from, checked against both themes, none of them a colour that already has a meaning in Kiln.
- **Sign in again** for an expired login. **Remove** asks first and says what goes: the login and that account's conversations on this PC, not the account itself. Not while one of its Sessions runs. Links are removed as links, never what they point to.
- These act at once, not on Save, and the page says so.
- By hand: a real second account, both working at the same time.
- Tests: the states of a row; cancelled and failed sign-in leaves nothing behind; removing one with links keeps the first account's files.
