---
id: SP-39
title: "Result cards: place, join, facts"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-18, SP-38]
base_sha:
status: todo
---
## Goal

A result card sits at the right Ticket, gathers later work, gets its figures from Kiln's records when the Session ends, and appears without agent input when there is something to say.

## Read first

Read only these.

- SPEC R-C2, R-C5, R-C10; decisions 003, 029, 035; SP-37 and SP-38 "Interfaces".
- `crates/core/src/result.rs:L194-373` (facts today, `raise`).
> #[derive(Debug, Clone, Copy, PartialEq, Eq)]
- `crates/core/src/ticket_prefs.rs:L43-62`.
> pub fn load(dirs: &Dirs) -> Self {
- `crates/core/src/index/query.rs:L15-40` (`parent`).
> pub struct IndexedTicket {
- `crates/core/src/ticket_usage.rs:L550-567`.
> pub fn session_total(
- `crates/core/src/retro/facts.rs:L26-58`.
> pub const PRICES_DATE: &str = "2026-12-24";
- `crates/core/src/retro/facts.rs:L225-232`.
> pub(crate) fn list_cost_micros(model: &str, tokens: &TokenCounts) -> Option<u64> {
- `crates/core/src/checks.rs:L38-95`.
> pub enum Outcome {
- `crates/core/src/digest.rs:L300-345`.
> impl DigestTracker {
- `crates/core/src/page_shots.rs:L55-126`.
> #[derive(Debug, Clone, PartialEq, Eq)]
- `crates/core/src/activity.rs:L283-320`.
> pub struct ActivityTracker {

## Files

- Modify: `crates/core/src/attach.rs`, `crates/core/src/drift.rs` (the lock only), `crates/core/src/result.rs`, `crates/core/src/result_record.rs`, `crates/core/src/ticket_prefs.rs`, `crates/core/src/settings.rs` (the field `scratch_result_cards` goes), its readers and rows in `crates/app/src/settings_view/`, `docs/FORMATS.md`, `docs/CLI.md`
- Test: `crates/core/tests/results.rs`

## Interfaces

Consumes: `Settings::result_cards` (SP-18), `hand_in`, `prune_pictures`, `UsageCounter::session_total`, `list_cost_micros`, `PRICES_DATE`, `files_fact`, `DigestTracker`, `page_shots::compare` and `edit_times`.

Produces:

```rust
pub fn home(index: &Index, tickets: &[TicketId]) -> Vec<(Option<TicketId>, Vec<TicketId>)>;  // one entry per card
pub(crate) fn session_facts(index: &Index, dirs: &Dirs, s: &SessionRecord) -> ResultFacts;
pub(crate) fn add_facts(total: &mut ResultFacts, one: ResultFacts, first: bool);
pub(crate) fn copy_pairs(ws: &Workspace, card: &str, pairs: &[Comparison]) -> Result<Vec<Picture>>;  // result_record.rs
```

`home` groups the IDs by their top ancestor, in first-seen order; each entry is the lowest Ticket containing all of its group, and that group. No IDs: `vec![(None, vec![])]`.

Figures of one Session: `secs` from start to end; `files` from `files_fact` (`Unknown` is `None`); `tokens` the sum of `session_total`; `cost_micros` the sum of `list_cost_micros` per model, `None` when nothing is recorded or any model has no price; `prices` is `PRICES_DATE` only with a cost; `checks` is (passed, failed) over the newest run of each (kind, scope) that ended `Pass` or `Fail`, `None` when there is none. `add_facts`: the first Session sets the values; later ones add `secs`, `files`, `tokens`, `cost_micros`, and `checks` is replaced; a figure missing on either side stays `None`.

Rules:
- `raise`, `hand_in` and every resolve of a result card (`drift.rs`, `attach.rs`) hold `decide::lock` and load the log inside it.
- An automatic join never touches a handed card's headline, outcome, body or `handed`: it adds the Session and its figures.
- A hand-in replaces content only when its Session is the only one in `facts.sessions`; else it merges. `facts`, `settled`, unnamed parts stay; put-aside is cleared.
- Sessions with shared cost stand in meta `shared_sessions`: they add time, files and checks and leave cost and tokens alone. `shared` is true only on a card without a cost.
- `attach` finds the card by `facts.sessions` and reads the last one.
- A Session on a card resolved before its last prompt may get a new card.
- `RAISE_WINDOW` limits automatic cards only. Cards with meta `ghost_root` (SP-40) are never joined.

## Tests

In `crates/core/tests/results.rs`; `ux-1.1`, `ux-1.2` are children of `ux-1`; `ux-1.1.1`, `ux-1.1.2` of `ux-1.1`:

- `a_card_sits_at_the_lowest_ticket_holding_all_work` (R-C5): `[1.1.1]` → `1.1.1`; `[1.1.1, 1.1.2]` → `1.1`; `[1.1.1, 1.2]` → `ux-1`; `[1.1.1, ux-2]` → two entries; `[]` → `[(None, [])]`.
- `scratch_gets_a_card_only_with_changes_or_a_result` (R-C5): a Scratch Session with no file change raises 0 cards; one that changed a file raises 1.
- `figures_come_from_the_records` (R-C2): a `claude-sonnet-5-6` record with 1000000 input and 100000 output tokens: `tokens` 1100000, `cost_micros` 3000000, `prices` `2026-12-24`; no checks run: `checks` is `None`.
- `an_unpriced_model_leaves_cost_out` (R-C2): model `x-1`: `cost_micros` and `prices` are `None`, `tokens` is set.
- `unrelated_tickets_share_the_cost_once` (R-C5): a hand-in with parts on `ux-1.1` and `ux-2`: two cards; after the Session ends the first has the cost, the second `shared` true and no cost.
- `later_work_joins_until_got_it` (R-C5): two Sessions on `ux-2` give one card with both IDs in `facts.sessions`; resolve it with `dismiss`, a third gives a second card.
- `a_stored_off_wins_but_a_hand_in_shows` (R-C2): `set_result_cards(ux-2, false)`: an ended Session raises 0; a hand-in from another gives 1.
- `an_automatic_join_keeps_what_was_handed_in` (R-C2): hand in "Built x" on `ux-2`; another Session on it ends without a hand-in: the headline stays "Built x", `facts.sessions` has both.
- `a_deleted_ticket_falls_back` (R-C5): hand in for `ux-1.2`, delete it, end the Session bound to `ux-2`: the card's `ticket` is `ux-2`; with a Scratch binding it is `None`.

## Steps

- [ ] Remove `Settings::scratch_result_cards` and every reader (grep the name in `crates/`): the Settings row becomes one for `result_cards`, "Cards for finished Sessions", replacing the hidden row SP-18 registered. An old file keeps the key as an unknown one.
- [ ] `ticket_prefs::result_cards` returns true when nothing is stored. `enabled` returns false when `settings.result_cards` is off, else the Ticket's value; Scratch follows the setting.
- [ ] `hand_in`: `home` over `ticket` of the draft and of its parts, else the Session's Ticket. One card per entry, with its parts (label-only parts on the first) and `facts.tickets`; entries after the first have `facts.shared` true.
- [ ] Join: the open result card of the same Workspace and Ticket without `tree` (Scratch: same Session only). Another Session: newer headline and outcome; lists newest first, deduplicated, cut to the SP-37 limits; `numbers` and `pictures` the newer when non-empty; parts replaced by the same ticket or label, else added.
- [ ] `raise` runs under `decide::lock`. For each ended Session: an open result card naming it and not in meta `settled` gets `add_facts` (no cost or tokens when `shared`), its ID in `settled`, the fallback for a Ticket that no longer resolves, and `append_result`. A Session on no card at all, open or resolved, with `events > 0`, `enabled`, and a Ticket or changed files gets the automatic card.
- [ ] Automatic card: `result_card` as today (title, last message as `body_md`, label `Got it`) plus `result`: headline = first non-empty line of the message, cut to 80, else `Session finished`; no lists; figures filled; meta `handed` false. It joins like a hand-in; a joined `body_md` is the newer message.
- [ ] When the card has no pictures, `compare` the Session's `dirs.page_shots_dir` folder; `copy_pairs` copies those with a `before`, at most 6 pairs and 20 MB, caption the URL cut to 80. A copy that fails leaves the card without pictures.
- [ ] Update FORMATS.md "Session result cards" and the default in the `ticket_prefs` part of `docs/FORMATS.md`; CLI.md "Result cards"; fix tests of the old default.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Ghost and tree cards (SP-40), Passed (SP-41), drawing (SP-42).

## Stop and report when
Standard.
