---
id: SP-13
title: "Continue fresh: rows 48, 50, 52, 53"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal
The continuation message always keeps its cards, never binds a Ticket by quotation, and a per-model limit applies to `[1m]` models.

## Read first
Read only these sections. SPEC R-M1 and R-M2, decision 018, rows 48, 50, 52 and 53 of `findings/06g`. Pattern to follow: the unit tests in `fresh.rs`.
Each citation below is where a section starts: read that whole function, block or heading section, no more.
- `crates/core/src/fresh.rs:L23-23`
> pub const EXPIRED_TOKENS: u64 = 100_000;
- `crates/core/src/fresh.rs:L44-44`
> pub struct State<'a> {
- `crates/core/src/fresh.rs:L56-56`
> pub fn reasons(settings: &Settings, s: &State<'_>) -> Vec<Reason> {
- `crates/core/src/fresh.rs:L179-179`
> pub struct Facts {
- `crates/core/src/fresh.rs:L296-296`
> fn cut(text: &str, max: usize) -> String {
- `crates/core/src/fresh.rs:L325-325`
> pub fn message(f: &Facts) -> String {
- `crates/core/src/fresh.rs:L419-419`
>     fn state(tokens: u64, expires: Option<i64>) -> State<'static> {
- `crates/core/src/session/mod.rs:L368-368`
>                 match &hook.kind {
- `crates/core/src/session/tests.rs:L108-108`
> fn started(binding: Binding, branch: Option<&str>) -> SessionRecord {
- `crates/core/src/session/tests.rs:L272-272`
> #[test]
- `crates/core/src/usage.rs:L44-44`
> fn model_id(raw: Option<&str>) -> Option<String> {
- `crates/core/src/usage/limits.rs:L101-101`
>         model_id: super::model_id(get("model", "id").and_then(Value::as_str)),
- `crates/app/src/terminal_area/launch.rs:L50-50`
>     fn fresh_reasons(&self, record: &SessionRecord) -> Option<(Vec<Reason>, u64)> {
- `crates/app/src/terminal_area/launch.rs:L129-129`
>     pub(crate) fn continue_fresh(
- `crates/core/src/session/launch.rs:L556-556`
>     if let Some(account) = account {
- `crates/app/src/e2e/fresh.rs:L42-42`
> fn report(h: &Harness, session: &str, tokens: u64) {
- `crates/app/src/e2e/fresh.rs:L121-121`
> fn a_large_idle_session_is_continued_beside_it_with_the_message_unsent() {
- `crates/app/src/e2e/start_box.rs:L144-144`
>         accounts: vec![Account {

## Files
- Modify: `crates/core/src/fresh.rs`, `crates/core/src/session/mod.rs`, `crates/core/src/usage.rs` (`model_id` becomes `pub(crate)`), `crates/app/src/terminal_area/launch.rs`, `docs/FORMATS.md` (the `[fresh_suggest_models]` row)
- Test: `crates/core/src/fresh.rs`, `crates/core/src/session/tests.rs`, `crates/app/src/e2e/fresh.rs`

## Interfaces
Nothing crosses sub-plans. New: `pub const CONTINUES: &str = "This continues an earlier Session whose context grew large."` in `fresh.rs`, used by `message`. `reasons` and `message` keep their signatures.

## Tests
- `a_model_limit_without_the_suffix_covers_the_long_context_model` (row 52, `fresh.rs`): limit `{"claude-opus-5-6": 500000}`, model `claude-opus-5-6[1m]`, `240000` tokens: `[]` (today the Size reason). With `{"claude-opus-5-6": 100, "claude-opus-5-6[1m]": 500000}`: also `[]`, the exact key wins.
- `a_long_context_key_offers_to_continue` (row 52, `e2e/fresh.rs`): `fresh_suggest_models = {"claude-opus-5-6[1m]": 150000}`, status line model id `claude-opus-5-6[1m]`, `160000` tokens, idle: the offer holds `(Size, 160000)` (today no offer, under the default `200000`).
- `the_message_at_its_fullest_keeps_the_cards` (row 48, `fresh.rs`): three asked of 400 characters, last message 2000, ten tasks of 200, 30 changed files with long names, check command 300, ten cards of 200, Ticket title, file and working doc of 300, log 300: at most `6000` characters and ends with `The cards: kiln cards list` (today ends with `…`).
- `a_quoted_ticket_id_does_not_bind_a_continuation` (row 50, `session/tests.rs`): Scratch Session, first prompt is `fresh::message` of Facts with asked `Do UX-7`: the binding stays `Binding::Scratch` (today `UX-7`).
- `words_typed_before_a_continuation_still_bind` (row 50, `session/tests.rs`): prompt `UX-9 now`, a line break, then that message: bound to `UX-9`.
- Extend `a_large_idle_session_is_continued_beside_it_with_the_message_unsent` (row 53, `e2e/fresh.rs`): the new record has `prompts == 0`; `account_of` of the new Session is `Some("work")`, as the old one's; the new terminal's screen rows, joined and with quote characters removed, contain `--model claude-opus-5-6`.

## Steps
Root causes:
- Row 48: the final cut to `6000` characters removes the tail, where the cards are.
- Row 50: the message quotes earlier prompts, and a Scratch Session's first prompt is searched for Ticket IDs.
- Row 52: the stored `status.model_id` has `[1m]` and the date stripped (the raw id is `model_arg`), and the lookup is exact.
- Row 53: the test asserts neither unsent, account nor model.

- [ ] Row 52 tests red. The app passes `status.model_arg` as `State.model`; `reasons` looks up that key, then `model_id` of it.
- [ ] Row 48 test red. Build the other parts first; Claude's last message gets `min(1600, 6000 - the rest with its separators and label)` characters. Keep the final cut as a guard. No other limit changes.
- [ ] Row 50 tests red. Search only the text before the first `CONTINUES` in the prompt. The fallback to the branch stays.
- [ ] Row 53: give the test an account: an `accounts` entry `work` through `set_context`, a first account in a temporary folder through `set_first_account` (never the real one), and a `SessionAccount` line appended to the old Session's log before continuing. Look for the model before the pasted message can scroll the typed line away. This describes working behaviour and passes at once; say so.
- [ ] In `docs/FORMATS.md`: a model name without a suffix also covers its `[1m]` and dated forms; an exact name wins.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Rows 49 and 51 (SP-24). The wording and order of the message stay as they are.

## Stop and report when
Standard.
