---
id: SP-40
title: One card per Ghost tree
kind: code
repo: kiln
model: sonnet
depends_on: [SP-34, SP-39]
base_sha:
status: todo
---
## Goal

The Ghosts of one allowed tree fill one result card, which counts in the inbox once.

## Read first

Read only these.

- SPEC R-C6, R-G2; decisions 003, 030, 035; SP-37, SP-38, SP-39 "Interfaces"; PLAN.md "Interfaces" SP-33, SP-34, SP-40.
- `crates/core/src/ghost/stage.rs:L90-197`.
> #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
- `crates/core/src/ghost/stage.rs:L284-345`.
> pub fn stage(&self) -> Stage {
- `crates/core/src/ghost/director.rs:L786-836` (how cards and the index are read).
> fn facts(&self, settings: &Settings) -> Result<Facts> {
- `crates/core/src/ghost/director.rs:L1085-1137`.
> fn ended(&mut self, ticket: &str, done: Done, quitting: bool) -> Result<()> {
- `crates/core/src/ghost/run.rs:L109-116`.
> #[derive(Debug, Clone, PartialEq, Eq)]
- `crates/core/src/ghost/run.rs:L896-908`.
> card: card(&why)?,
- `crates/core/src/session/launch.rs:L312-321` (`is_ghost`).
> pub fn is_ghost(dirs: &Dirs, id: &SessionId) -> bool {
- `crates/app/src/cards_model.rs:L236-243`.
> pub fn open_counts(cards: &[Card]) -> (usize, usize) {
- `crates/app/src/phone/api.rs:L550-562`.
> let roots = Roots::of(view);

## Files

- Create: `crates/core/src/ghost/tree_card.rs`
- Modify: `crates/core/src/cards.rs`, `crates/core/src/result.rs`, `crates/core/src/ghost/director.rs` (and `stage.rs`, `mod.rs` wiring), `crates/cli/src/result.rs`, `crates/app/src/cards_model.rs`, `crates/app/src/phone/api.rs`, `docs/FORMATS.md`, `docs/UI.md`
- Test: unit tests in `tree_card.rs` and `cards_model.rs`

## Interfaces

Consumes: `allowed_by` (SP-34), `Run::hook_change` (SP-33), `session_facts`, `add_facts` (SP-39), `decide::lock`, `is_ghost`.

Produces:

```rust
// cards.rs
pub fn counts(card: &Card) -> bool;   // open and asks for a look in the inbox
// ghost/stage.rs, on Run, serde default
pub problems: Vec<String>,
// result.rs: a Ghost's hand-in, kept without a card
pub fn hold(store: &CardStore, ws: &Workspace, index: &Index, session: &SessionRecord, draft: &ResultDraft, base: &Path, write: bool) -> Result<HandIn>;
// ghost/tree_card.rs
pub(crate) fn update(dirs: &Dirs, ws: &Workspace, index: &Index, repos: &[Repo], state: &State) -> Result<()>;
```

`counts`: the card is open, and either `result.tree` is absent, or `failed > 0`, `ended`, `stopped` or meta `counted`.

`hold` checks like `hand_in`, copies pictures into a new folder `.kiln/cards/<new id>/` and appends `{"v":1,"ts":...,"type":"ghost_result","workspace":...,"ticket":...,"session":...,"content":{...}}`; `CardLog.held: BTreeMap<(String, String), Held>` (Workspace, Ticket; `Held { session, content }`) keeps them. A later line merges by SP-39's join rules, so a fix step does not erase what the build handed in. It returns `Written` with no cards; the CLI then prints `handed in`. The CLI calls `hold` instead of `hand_in` when `is_ghost` and the Session has a Ticket.

Rules that settle doubt:
- Every Ghost card has meta `ghost_root`; `update` finds its open card by that, also for a lone Ticket. A Ticket already on an open card keeps that card's root when the yes changes.
- `counts` is also true with meta `counted`, set the first time it is true, so a resumed run never makes the inbox rise twice.
- `update` and `hold` load the log inside `decide::lock`. An error in `update` is logged and never fails `tick` or `shutdown`.

## Tests

In `crates/core/src/ghost/tree_card.rs`, a tree `ux-1` allowed with leaf children `ux-1.1` to `ux-1.4`, runs built by hand:

- `the_first_finished_part_makes_the_card` (R-C6): one run with a pull request: one card on `ux-1`, tree `total` 4, `finished` 1, `ended` false, `counts` false.
- `a_failed_part_makes_it_count_at_once` (R-C6): 3 parts done, 1 failed: `finished` 4, `failed` 1, `ended` true; after only the failed one of 4, `counts` is true.
- `a_stopped_tree_counts` (R-C6): 2 finished, the others stopped, none running: `stopped` true, `counts` true.
- `a_second_update_changes_nothing` (R-C6): a restart: `update` twice leaves one card, 1 part, and the file length unchanged.
- `two_parts_at_once_share_one_card` (R-C6): two threads call `update` with different finished runs, then both again: one card, 2 parts.
- `got_it_does_not_bring_old_parts_back` (R-C6): resolve the card, `update`: no new card; a newly finished third run makes one with 1 part.
- `a_lone_ticket_has_one_card` (R-C6): a Ticket without children: `update` twice leaves one card, `tree` absent, `counts` true.
- `a_part_without_a_hand_in_tells_the_report` (R-C6): title `Add x`, body `Did x`, problems `["no tests"]`, `hook_change` `changed .claude/settings.json`: headline `Add x`, notes `["Did x", "no tests", "changed .claude/settings.json"]`.

In `crates/app/src/cards_model.rs`:

- `an_unfinished_tree_card_is_not_counted` (R-C6): one open tree card, not ended, no failure: `open_counts` is `(0, 0)`; with `ended` true `(0, 1)`.

## Steps

- [ ] Add `counts`, `hold`, the `ghost_result` line, and `Run::problems`, set in `Director::ended` from `Outcome::Done` and `NotDone` reports.
- [ ] `update`, under `decide::lock`, from the saved runs, so it is safe to repeat. A part is finished when its run has `pr` or `failed`. Root = what `allowed_by` returns for the Ticket, else the Ticket.
- [ ] Part: content from `ghost_result`, else headline = `run.title` or the Ticket title (80), notes = body, then problems; `hook_change` is added as a note in both cases; at most 5 notes of 200, the hook note never cut off. State `Failed` for `run.failed` or outcome failed, `Open` for partial, else `Done`. Facts: every Ghost Session bound to the Ticket, via `session_facts` and `add_facts`.
- [ ] Card: the open card on the root with `tree`, else new, made at the first finished part. A finished run with no Session beyond those a resolved card lists is skipped, and those Sessions are not counted again in the figures. A part of the same Ticket is replaced. Kind Info, no `session`, title = `<root> <root title>`, option `dismiss` `Got it`, meta `{"type":"session_result","handed":true}`, `body_md` = `plain_text(&content, &parts)`, card facts = the sum of the parts. Write only when the record changed.
- [ ] Tree state: `total` = leaf Tickets under the root that have a part, a run, or are not done and allowed; `finished` = parts plus Tickets listed on resolved cards of this root; `failed` = failed parts; `ended` = `finished >= total`; `stopped` = there are unfinished runs under the root, all of them stopped, and none is running.
- [ ] A root equal to the Ticket with no children is no tree: the same card with `tree` absent, so it counts at once.
- [ ] Call `update` at the end of `Director::tick` and of `shutdown`. `raise` of SP-39 skips Ghost Sessions; `hand_in` never joins a tree card.
- [ ] The two places that count: `open_counts` (status bar chips and the card panel) also asks `counts`; the phone's card list in `api.rs` filters with `counts` instead of `is_open`. Phone push sends Decision cards only and needs no change.
- [ ] FORMATS.md: `ghost_result`, `problems`, when a tree card counts. UI.md "Ghosts panel": one sentence on the same.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Drawing parts and "5 of 12" (SP-42), one saved page per tree (SP-44), the phone's card view (SP-46), making `hook_change` (SP-33).

## Stop and report when
Standard.
