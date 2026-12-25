---
id: SP-10
title: "Shells under their own account: rows 24, 47"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: todo
---
## Goal
A shell of an added account stays under that account when split, opened beside or restored, and a continued Session is marked so only once its message is pasted.

## Read first
Read only these sections. Requirement R-M1 (decision 018). Pattern to follow: `open_account_shell`.
- `crates/app/src/terminal_area/launch.rs:L203-283`
> fn type_fresh_messages(&mut self, cx: &mut Context<Self>) -> bool {

- `crates/app/src/terminal_area/launch.rs:L351-466`
> pub(super) fn spawn_terminal(

- `crates/app/src/terminal_area/launch.rs:L530-661`
> fn begin(

- `crates/app/src/terminal_area/launch.rs:L918-949`
> pub fn split(&mut self, window: WindowId, axis: Axis, cx: &mut Context<Self>) {

- `crates/app/src/terminal_area/restoring.rs:L136-167`
> fn saved_tab(&self, tab: &Tab) -> Option<SavedTab> {

- `crates/app/src/terminal_area/restoring.rs:L301-454`
> fn restore_steps(

- `crates/core/src/restore.rs:L39-57`
> pub struct SavedTab {

- `docs/FORMATS.md:L928-951`
> `<local app data>/restore.json` (`KILN_DATA_DIR` overrides the data folder) records the open terminals for "Re

- `crates/app/src/e2e/fresh.rs:L55-140`
> fn offered(name: &str) -> (Harness, Entity<Ticker>, Entity<TerminalArea>, String) {

- `crates/app/src/e2e/restore.rs:L21-71`
> fn saved(h: &Harness) -> Option<RestoreFile> {

## Files
Create: `crates/app/src/e2e/account_shells.rs`
Modify: `crates/app/src/terminal_area/launch.rs`, `crates/app/src/terminal_area/restoring.rs`, `crates/core/src/restore.rs`, `crates/app/src/e2e.rs` (mod line), `docs/FORMATS.md`
Test: `crates/app/src/e2e/account_shells.rs`, `crates/app/src/e2e/fresh.rs`, `crates/core/src/restore/tests.rs`

## Interfaces
Consumes: `accounts::folder`, `accounts::share::share`, `accounts::LOGIN_ENV`, `accounts::ENV_CLAUDE_DIR`.
Produces:
- `SavedTab` gains `#[serde(default, skip_serializing_if = "Option::is_none")] pub account: Option<String>`. `RESTORE_VERSION` stays 1.
- Private, in launch.rs: `fn account_shell(&mut self, folder: PathBuf, id: String, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, TerminalId, TabSpec, &mut Context<Self>) + 'static)`. It shares off the UI thread, spawns with `CLAUDE_CONFIG_DIR` set and `LOGIN_ENV` removed, records `terminal_accounts`, then calls `then` to place the tab.

## Tests
App tests go in `account_shells.rs` unless said otherwise. Account id `work`, data dir `<data>`.
- `a_split_of_an_account_shell_stays_under_the_account` (row 24): open the `work` shell, split right; the new terminal's `spec().env` has `CLAUDE_CONFIG_DIR` = `<data>/accounts/work`, `spec().env_remove` holds every name of `LOGIN_ENV`.
- `a_new_tab_beside_an_account_shell_stays_under_the_account` (row 24): the same through the new-shell action.
- `a_split_of_your_own_shell_sets_no_account_folder` (row 24): own-login shell, split; `spec().env` has no `CLAUDE_CONFIG_DIR`.
- `a_restored_account_shell_comes_back_under_the_account` (row 24): save, restart, restore; `CLAUDE_CONFIG_DIR` = `<data>/accounts/work`.
- `a_shell_of_a_removed_account_stays_on_offer` (row 24): remove `work` from Settings, then restore; no terminal opens and the item is still offered with the error `no Claude account "work" in Settings`.
- `a_saved_tab_keeps_its_account` (row 24), core tests: a tab without `account` reads `None`; `Some("work")` writes `"account":"work"` and reads back; `None` writes no `account` key.
- `a_session_is_continued_only_once_its_message_is_pasted` (row 47), fresh.rs: after `continue_fresh` there are 2 chips and `continued_label(old)` is `None`; after the `SessionStart` hook and the paste it is `Some`.
- `a_typed_into_session_is_not_marked_continued` (row 47), fresh.rs: type in the new tab before the hook; the notice shows and `continued_label(old)` stays `None`.

## Steps
Root causes. Row 24: `spawn_terminal` passes an empty environment for split and new tab, and `SavedTab` holds no account, so both run under the own login. Row 47: `type_fresh_messages` calls `store.continued` as soon as the tab is open, before the paste.
- [ ] Write `a_split_of_an_account_shell_stays_under_the_account` first and see it fail on the env assertion; then the other tests.
- [ ] Extract `account_shell` from `open_account_shell`, which calls it; its tests stay green.
- [ ] `split` and `new_tab` take the account of the active terminal from `terminal_accounts` (in `split`, read it before the async folder lookup) and use `account_shell`. No entry means the own login. The bar's Shell button path (`(Shell, None)`) must still use the own login. Raise `starting` as other opens do; do not set `shell_starting` for split or new tab.
- [ ] Add `account` to `SavedTab`, fill it for shell tabs from `terminal_accounts`, and restore it through a new `Job` variant that shares off the UI thread. A missing account fails the item and keeps it on offer; never fall back to the own login.
- [ ] Set `continued` (and `save_fresh`) only where `paste_fresh` returned true. The typed-into and already-prompted paths drop the entry without marking.
- [ ] In fresh.rs, `new_session()` waits for 2 chips only, not for `continued_label`.
- [ ] Add `account` to the tab fields in the restore.json section of `docs/FORMATS.md`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
The start box (SP-22), account names (SP-20), restored Claude Sessions (they already carry their account).

## Stop and report when
Standard.
