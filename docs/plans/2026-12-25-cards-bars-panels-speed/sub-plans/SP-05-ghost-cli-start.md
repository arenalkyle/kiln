---
id: SP-05
title: "kiln ghost start beside the app, token counts: rows 35, 36, 67"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-04]
base_sha:
status: todo
---
## Goal
`kiln ghost start` hands its wish to whoever directs the Ghosts, Ghost Sessions raise no Script cards, and token booking is proven or fixed.

## Read first
Read only these sections. SPEC R-M1 and R-M2; rows 35, 36 and 67 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings`.
- `crates/cli/src/ghost.rs:L108-204`
>         GhostCmd::Start { ticket, json } => {
- `crates/core/src/ghost/director.rs:L477-538` (pattern: the stop file and its lock)
> /// The Tickets, or [`EVERY`], the user asked to stop.
- `crates/core/src/ghost/director.rs:L613-647`
>     pub fn new(ws: Workspace, dirs: Dirs, runner: Arc<dyn Runner>) -> Result<Self> {
- `crates/core/src/ghost/director.rs:L1140-1201`
>     fn used(&mut self, session: &str) -> Result<Option<crate::ticket_usage::ModelTokens>> {
- `crates/app/src/terminal_area/ghosts.rs:L136-190`
>     fn work(
- `crates/core/src/scripts/card.rs:L368-440`
> pub fn raise(
- `crates/core/src/session/launch.rs:L311-320`
> /// Whether the Session is a Ghost's, from its log.
- `crates/core/src/scripts/card_tests.rs:L36-96`
>     /// Logs an ended Session that ran `commands`, syncs, and returns the Script cards raised.

## Files
- Modify: `crates/core/src/ghost/director.rs`, `crates/cli/src/ghost.rs`, `crates/app/src/terminal_area/ghosts.rs`, `crates/core/src/scripts/card.rs`
- Test: `crates/core/tests/ghost_director.rs`, `crates/core/src/scripts/card_tests.rs`, the tests of `crates/cli/src/ghost.rs`
- Docs: `docs/CLI.md`, `docs/FORMATS.md`

## Interfaces
Consumes (SP-03): `load_runs`, `load_state_of`, `stop_requests(dirs, ws)`, `take_back_stop`. (SP-04): the worker's Start handling, which refuses a Ticket that is not allowed.
Produces:
```rust
// ghost/director.rs
pub fn directed(dirs: &Dirs) -> Option<String>;          // Workspace key of the live director
pub fn request_start(dirs: &Dirs, ws: &Workspace, ticket: Option<&str>) -> Result<()>;
pub fn take_start_requests(dirs: &Dirs, ws: &Workspace) -> Result<Vec<Option<String>>>;
pub fn start_pending(dirs: &Dirs, ws: &Workspace) -> bool;
```
`ghosts-director.json`: `{"workspace":"<key>"}`, written by `Director::new`, read only while `ghosts.lock` is held. `ghosts-start.json`: an array of `{"workspace":"<key>","ticket":<id or null>}`, under the stop file's lock. `Director::new` empties its Workspace's entries, so a wish never outlives its director.

## Tests
- `a_start_request_is_taken_once` (row 67), core tests: `request_start(dirs, ws, Some("kiln-1"))`; `take_start_requests` returns `[Some("kiln-1")]`, the second call `[]`.
- `start_beside_a_director_hands_the_wish_over` (row 67), cli unit: a live `Director` of the same Workspace; `start` returns Ok, `take_start_requests` holds the Ticket, and no second director was made.
- `start_beside_a_director_of_another_workspace_says_so` (row 67), cli unit: the error contains "is directing the Ghosts of" and that Workspace's key; no request is written.
- `a_new_director_drops_old_start_requests` (row 67), core tests: a request written, then `Director::new`; `take_start_requests` returns `[]`.
- `a_ghost_session_raises_no_script_card` (row 35), `card_tests.rs`: the long command of `approval_saves_exactly_what_was_shown`, in a Session whose log also has the `session_ghost` event: 0 cards; without it: 1 card.
- `a_step_books_the_tokens_of_its_transcript` (row 36), core tests: a fake runner that writes a hook line naming a transcript with 10 input and 5 output tokens; after the step the run's `tokens` values sum to 15.

## Steps
Root causes: the CLI makes its own `Director`, which fails on the lock (row 67); `scripts::card::raise` takes every ended Session, a Ghost's fixed build and test commands too (row 35).
- [ ] Write the tests; see rows 67 and 35 fail.
- [ ] `start` with `directed(dirs)`: another Workspace fails as above. The same one: a named Ticket is checked first (it exists, and is allowed or has a run), else fail with "<id> is not allowed for Ghosts"; then `request_start`, wait up to 5 s for `start_pending` to turn false. Print "Kiln is directing the Ghosts; it has taken the start of <id or all stopped Ghosts>." or "...has not taken it yet; it starts when it does." `--json`: `{"ticket":<id or null>,"handed_over":true,"taken":<bool>}`. Exit 0.
- [ ] Each director takes the requests once a tick, in the app's worker and in the CLI's `drive`, and treats each as a Start (`None`: restart every stopped run). A failure shows in the app's error line.
- [ ] Row 35: `raise` leaves Ghost Sessions (`session::is_ghost`) out of both the fresh Sessions and the steps it detects from.
- [ ] Row 36: run the test. If it fails, fix the cause in `used` or `book`. If it passes as written, keep it and report the row closed: "booking works when the hook log names a transcript".
- [ ] Update the docs.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Stop requests (SP-03), the tree rule (SP-34), usage totals by group (their own sub-plans).

## Stop and report when
Standard.
