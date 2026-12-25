---
id: SP-20
title: One function for account names
kind: code
repo: kiln
model: sonnet
depends_on: [SP-18, SP-19]
base_sha:
status: done
---
## Goal
One function names every Claude account, so the box, Settings, tooltips, usage, status bar and `kiln usage` say the same name.

## Read first
Read only these sections. Requirement R-S3, decision 014. Pattern to follow: `First` and `folder`. `TerminalArea` is in `crates/app/src/terminal_area.rs`.
- `crates/core/src/accounts.rs:L22-121`
> pub const ENV_CLAUDE_DIR: &str = "CLAUDE_CONFIG_DIR";

- `crates/app/src/settings_view/sections/accounts.rs:L115-248`
> pub fn watch_sessions(&mut self, area: &Entity<TerminalArea>, cx: &mut Context<Self>) {

- `crates/app/src/settings_view/sections/accounts.rs:L395-415`
> if this.accounts.pending.as_ref().map(|p| p.turn) != Some(turn) {

- `crates/app/src/settings_view/sections/accounts.rs:L505-580`
> pub fn account_message(&self) -> Option<&str> {

- `crates/app/src/terminal_area/poll.rs:L139-186`
> const POLL_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

- `crates/app/src/terminal_area/poll.rs:L342-381`
> pub(super) fn start_polling(&mut self, cx: &mut Context<Self>) {

- `crates/app/src/settings_view.rs:L331-337`
> s.folder_accounts = disk.folder_accounts;


Callers of today's names, all to change:
- `crates/app/src/start_box.rs:L26-48`
> pub(crate) const FIRST_NAME: &str = "Your own login";

- `crates/app/src/start_box.rs:L509-519`
> fn render_accounts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {

- `crates/app/src/notifications.rs:L268-286`
> let further = self.settings().map(|s| s.accounts.clone());

- `crates/app/src/terminal_area/cards.rs:L99-111`
> fn account_limits(report: &UsageReport, further: &[Account]) -> Vec<(Option<String>, Limits)> {

- `crates/app/src/terminal_area/launch.rs:L685-699`
> pub(crate) fn account_mark(

- `crates/app/src/ticker.rs:L375-381`
> let further = area.settings().map(|s| s.accounts.clone());

- `crates/app/src/usage_panel.rs:L60-87`
> pub fn by_account(

- `crates/app/src/app.rs:L985-998`
> fn accounts_changed(

- `crates/cli/src/usage.rs:L302-372`
> fn account_name(further: &[Account], id: Option<&str>) -> String {

## Files
Modify (core and app logic): `crates/core/src/accounts.rs`, `crates/app/src/start_box.rs`, `crates/app/src/terminal_area.rs`, `crates/app/src/terminal_area/poll.rs`, `crates/app/src/settings_view/sections/accounts.rs`, `crates/cli/src/usage.rs`
Modify (callers, a line or few each): `crates/app/src/notifications.rs`, `crates/app/src/terminal_area/cards.rs`, `crates/app/src/terminal_area/launch.rs` (bar tooltip and edge), `crates/app/src/ticker.rs` (status bar), `crates/app/src/usage_panel.rs`, `crates/app/src/app.rs`, `crates/app/src/settings_view.rs`
Test: `crates/core/src/accounts.rs`, `crates/app/src/e2e/accounts.rs`, `crates/app/src/e2e/status_bar.rs`, `crates/cli/tests/usage.rs`
Docs: `docs/adr/0019-claude-accounts.md` (Consequences: Kiln reads three fields of `.claude.json`), `docs/CLI.md`, `docs/FORMATS.md`

## Interfaces
Consumes: `Settings.first_account_name: String` ("" = none, SP-18).
Produces, in core `accounts.rs`:
```rust
pub struct Profile { pub display_name: Option<String>, pub full_name: Option<String>, pub email: Option<String> }
pub fn read_profile(claude_json: &Path) -> Profile;          // missing or broken file: all None
pub struct AccountName { pub id: Option<String>, pub name: String, pub email: Option<String> }
pub fn account_names(settings: &Settings, status_email: &dyn Fn(Option<&str>) -> Option<String>,
                     profile: &dyn Fn(Option<&str>) -> Profile) -> Vec<AccountName>;  // first account first
```
`TerminalArea::account_names(&self) -> &[AccountName]`.
Decided here:
- `pub fn claude_json(dirs, first: Option<&First>, settings: &Settings, id: Option<&str>) -> Option<PathBuf>` (`dirs` is the type `folder` takes): `first.json` for the first account, else `folder(..)` joined with `.claude.json`.
- `TerminalArea::note_status_email(&mut self, id: Option<String>, email: Option<String>, cx)` and `TerminalArea::account_profile(&self, id: Option<&str>) -> Profile`.
- `start_box::account_label(names: &[AccountName], further: &[Account], id: Option<&str>) -> (String, Option<String>)`: name from `names`, colour from `further`, unknown id still "A removed account". `FIRST_NAME` and `account_name` go.
- `SettingsEvent::AccountsChanged` gains `first_account_name: String`.

## Tests
- `each_step_of_the_name_order_is_used_in_turn` (R-S3), core: one further account `work` with name "". Profile with display "Dee", full "Dee Day", email `d@x` gives "Dee"; without display "Dee Day"; email only "d@x"; empty gives "Account 2" for `work` and "Main account" for the first.
- `a_blank_or_email_nickname_counts_as_missing` (R-S3), core: account name "A@X.com" or "   ", profile display "Ada", email `a@x.com`, gives "Ada".
- `a_stale_claude_json_is_ignored` (R-S3), core: profile display "Old", email `old@x`; status email `new@x` gives "new@x"; status `None` gives "Old".
- `two_equal_names_show_their_emails` (R-S3), core: both display "Ada", emails `a@x`, `b@x`, give "a@x", "b@x".
- `a_missing_broken_or_blank_profile_reads_as_nothing` (R-S3), core: missing file and `{` give all `None`; `{"oauthAccount":{"displayName":" ","emailAddress":"a@x"}}` gives only email `a@x`.
- `signing_in_leaves_the_name_empty` (R-S3), e2e/accounts.rs (replaces the e-mail name assertion): after sign-in the saved `account.name` is "".
- `the_first_account_takes_a_nickname` (R-S3), e2e/accounts.rs: type "Home" in the first row; saved `first_account_name` is "Home" and `account_names()[0].name` is "Home".
- `kiln_usage_says_the_shown_name` (R-S3), cli/tests/usage.rs: `first_account_name` "Home" gives part name "Home" and `--account Home` selects it; with "" and no `.claude.json` the name is "Main account".

## Steps
- [ ] Write the core tests, see them fail, add `Profile`, `read_profile`, `account_names`, `claude_json`. Fields are `oauthAccount.displayName`, `.fullName`, `.emailAddress`; absent, not a string or blank is `None` (`fullName` may well be absent).
- [ ] Rules: nickname is trimmed, non-blank and not equal (ignoring ASCII case) to the account's e-mail; then display name, full name, e-mail, "Main account" or "Account N" (N = index in `settings.accounts` + 2). The e-mail is the status e-mail, else the profile's. The profile's names count only if the status e-mail is `None` or equals the profile e-mail. Equal names are replaced by their e-mail when they have one.
- [ ] TerminalArea keeps profiles, status e-mails and `account_names`. Recompute in `set_context` (no file read), after `note_status_email` and after a poll. The poll reads `.claude.json` off the UI thread, cached by modified time and length. Under `cfg(test)` use only a first account set by `set_first_account`, never the environment.
- [ ] Start box and Settings login checks call `note_status_email`. Kiln runs no extra `claude` for names.
- [ ] Move every caller under Files to `account_names`; update the "Your own login" assertions in `e2e/status_bar.rs`, `usage_panel.rs` tests and `cli/tests/usage.rs`.
- [ ] Remove the e-mail copy at sign-in (`crates/app/src/settings_view/sections/accounts.rs`).
- [ ] Settings, Accounts: the first account gets the name input too (no colour swatches), saved to `first_account_name`; every input's placeholder is the fallback name. Pass the field through `AccountsChanged`, `accounts_changed` and Save's disk re-read.
- [ ] `kiln usage` passes `status_email = |_| None` and `--account` also matches the shown name. Its tests set `CLAUDE_CONFIG_DIR` to a temp dir.
- [ ] Update the three docs.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
The box's layout and account rows (SP-22), the usage panel redesign (SP-32), `accounts::share`.

## Stop and report when
Standard.
