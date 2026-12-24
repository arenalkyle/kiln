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

Check first, done 2026-12-23 on Windows with Claude Code 2.1.358 and throwaway folders:

- Junctions: **fail** where Kiln has Windows' Redirection Guard, which a Kiln started by its installer has and passes to every terminal: a junction made without administrator rights cannot be followed (`claude` found no skills, agents, commands or plugins). Fallback used: Kiln tries the link, checks that it can read through it, and copies the folder otherwise. Claude Code did see the skill, agent, command and plugin in copied folders. Following a junction without the guard is untried.
- `plugins`: `installed_plugins.json` and `known_marketplaces.json` hold absolute paths below the config folder. Through a link, an install from a further account would record paths that break when it is removed, so `plugins` is always copied.
- Two accounts at once: a throwaway folder reported signed out beside the signed-in first one, so Windows keeps logins per folder. A second real login, and the macOS keychain, are in MANUAL-CHECKS.md.

Decisions (51.1):

- The Session's account is its own log line, `session_account`, read by `session::account_of`; older builds skip it.
- `status`, `sign_in` and `sign_out` take no folder for the first account: naming `~/.claude` would move its `.claude.json`.
- `status` also reads `subscriptionType`, the plan 51.2 shows.
- A folder that already holds files is copied, not replaced by a link.
- `remove_folder` deletes only Kiln's own folder for the id; a `dir` the user chose is left.
- A copied file removed in the first account is removed in the other, unless changed there.
- No backups inside `.git`: the first account wins there without a notice.
- Login keys of `settings.json` are left out of the copy, with a notice when it is written; a `settings.json` that is not a JSON object is not copied.
- A further account's terminal and `claude auth` do not inherit `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` or `CLAUDE_CODE_OAUTH_TOKEN` (`SpawnSpec::env_remove`).
- The plugin lists' paths are re-pointed to the account's folder by parsing the JSON; on Windows either separator and any case match.
- A folder inside the first account's is refused before it is made, judged by its nearest existing ancestor.
- A notice says when a non-empty MCP server list is replaced, and when the sync waits for a running Claude.
- The Session record and the index (schema 6) get `account`; older indexes are upgraded in place.
- The link-to-copy fallback is tested by passing the link maker in.

Left for 51.2/52.2:

- `accounts/share.rs`: re-point only paths under `<first>/plugins`.
- `mcp()`: give the "replaced" notice only if the account's list differs from what Kiln last wrote.
- An older build rebuilding a newer index leaves `account` null for those Sessions.
- `sign_in` still runs `create_dir_all` on a `dir` inside the first account's folder.
- `PreparedSession.notices` is shown nowhere; resume and 52.1 must pass `StartOptions.account`.

## 51.2 The Accounts section (builder)
- Files: `settings_view/sections/accounts.rs`, new `crates/app/src/accounts_model.rs`, `e2e/accounts.rs` (new), `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
- One row per account: colour, name, email, plan, signed in or not. The present login is the first row, without setup.
- **Add account:** the browser opens, the row says "Waiting for the browser" with Cancel, then shows the email, which is the name until changed. Eight colours to choose from, checked against both themes, none of them a colour that already has a meaning in Kiln.
- **Sign in again** for an expired login. **Remove** asks first and says what goes: the login and that account's conversations on this PC, not the account itself. Not while one of its Sessions runs. Links are removed as links, never what they point to.
- These act at once, not on Save, and the page says so.

Decisions (51.2):

- The first row is "Your own login", without colour, name field or Remove; it offers **Sign in** only when signed out.
- Further rows always offer **Sign in again**, as an expired login cannot be told from a good one.
- The colours are lime, teal, indigo, violet, purple, magenta, pink and slate, stored by name.
- Name and colour are written as they are changed. A new account is written once it is signed in.
- One sign-in at a time. Closing the Settings page cancels it. Cancel is offered while Claude waits for the browser.
- Remove drops the settings entry first, then signs out and deletes the folder; if the folder stays, the entry comes back. A failed sign-out is said and does not stop the removal.
- The `claude` of the agent command signs in when it is named by a path, else the one on `PATH`.
- A Session runs while it has not ended; a removal is refused then, also at the confirming click.
- By hand: a real second account, both working at the same time.
- Tests: the states of a row; cancelled and failed sign-in leaves nothing behind; removing one with links keeps the first account's files.
