---
id: SP-22
title: The new start box
kind: code
repo: kiln
model: sonnet
depends_on: [SP-10, SP-20, SP-21]
base_sha:
status: todo
---
## Goal
The start box shows Search and Start on top, folders and accounts side by side with what each account has left, and works by keyboard.

## Read first
Read only these sections (line numbers are from before SP-20 and SP-21). Requirements R-S2, R-S4, R-S5, decisions 014 and 033. Pattern to follow: the box's own folder list.
- `crates/app/src/start_box.rs:L56-205`
> pub struct Row {

- `crates/app/src/start_box.rs:L220-295`
> fn accounts(&self, cx: &gpui::App) -> Vec<Account> {

- `crates/app/src/start_box.rs:L328-372`
> fn step(&mut self, by: isize, cx: &mut Context<Self>) {

- `crates/app/src/start_box.rs:L509-663`
> fn render_accounts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {

- `crates/app/src/status_bar_model.rs:L9-27`
> pub const WARNING_AT: u32 = 75;

- `crates/app/src/accounts_model.rs:L103-150`
> pub enum Login {

- `crates/app/src/session_bar.rs:L663-725`
> fn render_popover(

- `crates/app/src/e2e/start_box.rs:L79-200`
> fn the_box_starts_a_shell_by_keyboard_in_a_filtered_folder_with_one_account() {

- `crates/app/src/e2e/status_bar.rs:L295-320`
> settings.accounts = vec![kiln_core::settings::Account {

- `docs/UI.md:L26-41`
> ## Terminals

## Files
Modify: `crates/app/src/start_box.rs`, `crates/app/src/accounts_model.rs`, `crates/app/src/terminal_area/keymap.rs` (call `start_box::bind_keys`), `docs/UI.md`
Test: `crates/app/src/start_box.rs`, `crates/app/src/e2e/start_box.rs`

## Interfaces
Consumes: `TerminalArea::account_names(&self) -> &[AccountName]` and `note_status_email` (SP-20); `status_bar_model::level`; `TerminalArea::usage().of(id).limits.five_hour`.
Produces (private unless said):
- `fn account_line(plan: Option<&str>, used: Option<u32>) -> (String, Level)`
- `Login::plan_words(&self) -> Option<String>` ("max" gives "Max plan"), used by `Login::line` too.
- `pub(crate) fn bind_keys(cx: &mut App)`: `tab` and `shift-tab` in contexts `StartBox` and `StartBox > Input`.
- Test only: `parts::BOUNDS` by name: "box", "search", "go", "folders", "accounts".

## Tests
e2e tests in `e2e/start_box.rs`; window resized with `simulate_resize`.
- `one_account_is_narrow_and_lists_no_accounts` (R-S2): window 1000 x 700, no further account; box content 360 px, no "accounts" part.
- `five_accounts_and_twenty_folders_scroll_apart` (R-S2): 1000 x 700; content 580 px, folders 280 px high, accounts 140 px; scrolling folders moves neither "search" nor "go".
- `a_narrow_window_has_one_column` (R-S2): 640 x 700; content 360 px, "accounts" top is below "folders" bottom.
- `an_account_line_says_plan_and_what_is_left` (R-S4), start_box.rs: used 38 gives ("Max plan · 62% left", Normal); 75 gives 25% left, Warning; 90 gives 10% left, Danger; no reading gives ("Max plan", Normal); no plan, no reading gives "".
- `a_picked_account_survives_a_folder_change` (R-S5, C-007): pick `work`, press Down in the search, then type a filter; `account()` stays `Some("work")`.
- `signed_out_signs_in_for_claude_and_a_shell_starts` (R-S4): signed out, Enter on Claude opens no terminal and begins sign-in; on Shell it opens one.
- `tab_goes_round_search_folders_accounts_and_start` (R-S2): Tab visits search, folders, Browse, accounts, Start, search; Shift+Tab goes back.
- `arrows_move_the_focused_list_and_enter_starts` (R-S2): Down in accounts changes the account, not the folder; Enter opens one terminal under it.

## Steps
Root cause (R-S5): `select` and the filter's change handler set `picked = None`.
- [ ] Write the pick test, see it fail, remove both resets. `open` still resets.
- [ ] Header: one row, search field (flex) and the one primary button ("Start Claude" / "Start shell") right; no title. It is outside every scrolling area.
- [ ] Widths: 360 px with no further account; else 580 px, folders left, accounts right; below 660 px of window width one column of 360 px, folders then accounts. Each list is its own `ListBox`, max 280 px; in one column cap each at half of (window height - 140 px), at least 84 px. Browse, path field and errors sit under the folders.
- [ ] Replace the dropdown (`accounts_open` goes) with rows of `ListBoxOption`: colour dot, name, second line `account_line`, amber (`theme.warning`) or red (`theme.danger`) on that line; the accessible name says name and line. A click picks and keeps the keyboard in the list. At `open`, check the login of every account.
- [ ] Signed out and Claude: the header button reads "Sign in" and signs in (also on Enter), disabled while signing; under the header "This account is not signed in." or "Waiting for the browser". Shell shows neither and starts.
- [ ] Keys: ring search, folders, Browse, path field when shown, accounts (when listed), Start. Up and Down in the search keep moving the folder; in a focused list they move in it and scroll it into view. Enter starts from search and both lists; on Browse and Start it presses the button. Esc closes. Focused lists show the focus ring.
- [ ] Update the box's description in the Session bar bullet of `docs/UI.md`; update the old e2e tests that relied on the dropdown or on Enter starting while signed out. Report changed screenshots.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Name rules and nicknames (SP-20), the bar's buttons and shortcut (SP-21), accounts of split and restored shells (SP-10), blocking Start at a used-up limit.

## Stop and report when
Standard.
