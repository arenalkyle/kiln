---
id: SP-41
title: Old decisions move to Passed
kind: code
repo: kiln
model: sonnet
depends_on: [SP-19, SP-37]
base_sha:
status: done
---
## Goal

An open Decision card whose Session ended or whose Ticket closed leaves the inbox and is listed as Passed with the agent's answer.

## Read first

Read only these.

- SPEC R-C4; decisions 005, 035; PLAN.md "Interfaces", SP-41 block.
- `crates/core/src/cards.rs:L450-467`.
> pub fn append_resolved(&self, id: &str, option_key: &str, at: OffsetDateTime) -> Result<()> {
- `crates/core/src/cards.rs:L540-575`.
> fn apply_line(&mut self, line: &str) -> bool {
- `crates/core/src/restore.rs:L40-57`.
> #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
- `crates/core/src/restore.rs:L155-240`.
> pub fn tabs(&self) -> Vec<&SavedTab> {
- `crates/core/src/restore.rs:L382`.
> pub fn conversation(dirs: &Dirs, session: &str) -> Conversation {
- `crates/core/src/restore.rs:L476-589`.
> pub fn build(
- `crates/core/src/drift.rs:L309-318`.
> pub fn suppressed(log: &CardLog, session: &str, other: &Binding) -> bool {
- `crates/core/src/index/sessions.rs:L260-295`.
> let mut cards = match known {
- `crates/core/src/ghost/director.rs:L437-450` (`load_state`).
> pub fn load_state(dirs: &Dirs) -> Result<State> {
- `crates/app/src/cards_model.rs:L321-354`, also `docs/UI.md` "Decision cards".
> fn answer_given(card: &Card) -> Option<String> {

## Files

- Modify: `crates/core/src/cards.rs`, `crates/core/src/restore.rs`, `crates/core/src/drift.rs`, `crates/core/src/index/sessions.rs`, `crates/app/src/cards_model.rs`, `docs/FORMATS.md`, `docs/UI.md`, `docs/CLI.md`
- Test: unit tests in `crates/core/src/cards.rs`, `crates/core/src/restore.rs`, `crates/app/src/cards_model.rs`

## Interfaces

Produces:

```rust
// cards.rs
pub const PASSED: &str = "passed";                           // card_resolved option, text = the agent's answer, "reason"
pub enum PassedReason { SessionEnded, TicketClosed }
pub fn pass_old(store: &CardStore, sessions: &[SessionRecord], closed: &dyn Fn(&str) -> bool, restorable: &dyn Fn(&str) -> bool, now: OffsetDateTime) -> Result<usize>;
impl CardStore { pub fn append_passed(&self, id: &str, answer: Option<&str>, reason: PassedReason, at: OffsetDateTime) -> Result<()>; }
// restore.rs: Session IDs Kiln can still restore
pub fn restorable(dirs: &Dirs, now: OffsetDateTime) -> HashSet<String>;
```

The line: `{"v":1,"ts":...,"type":"card_resolved","id":...,"option":"passed","text":"<card.answer>","reason":"session_ended"}` (`ticket_closed` for the other reason). Loading sets `meta.passed_reason` to that string. An older Kiln shows the card as resolved.

A card passes when it is open, its meta `type` is `agent_decision` or `drift`, its `session` is one of `sessions` (so cards of other Workspaces are untouched), and either `closed(ticket)` (reason `ticket_closed`, checked first) or that Session's state is `Ended` and not `restorable(id)` (`session_ended`). Put-aside cards pass too.

## Tests

In `crates/core/src/cards.rs`:

- `an_ended_sessions_question_passes` (R-C4): `agent_decision` card with answer `yes`, Session `Ended`: returns 1; option `passed`, text `yes`, `meta.passed_reason` `session_ended`.
- `a_closed_ticket_passes_a_live_sessions_question` (R-C4): Session running, `closed` true: returns 1, reason `ticket_closed`.
- `a_restorable_or_waited_on_card_stays` (R-C4): `restorable` true: returns 0, card open.
- `other_cards_stay` (R-C4): a finding card, a script proposal and an `agent_decision` card of a Session not in `sessions`: returns 0.
- `a_second_pass_changes_nothing` (R-C4): after the first test, a second call returns 0 and the file length is unchanged.

In `crates/core/src/restore.rs`:

- `claude_tabs_with_a_transcript_are_restorable` (R-C4): a restore file with one such tab and one whose transcript is gone: exactly the first Session ID.

In `crates/app/src/cards_model.rs`:

- `a_passed_card_shows_the_answer_and_why` (R-C4): answer `yes`, reason `session_ended`: `resolved` is `Passed: yes. Session ended`; a drift card with `ticket_closed`: `Passed. Ticket closed`.

## Steps

- [ ] `append_passed`, the `reason` in `apply_line`, and `pass_old` holding `decide::lock` from load to the last write.
- [ ] `restorable`: the Session IDs of Claude tabs in the current and the last restore file whose `Offer::build` item (empty open set) is not blocked.
- [ ] `drift::suppressed` also holds for a card resolved with `PASSED`; without this the next sync raises the same drift card again and passes it again.
- [ ] In `sync_sessions_and_cards`, after stale Sessions are ended and where `result::raise` runs (same `opts.results` condition), call `pass_old`. This covers the app's poll, its start and the CLI, and picks up a closed Ticket at the next sync. From `load_state`, collect the card IDs of every run's `cards`, then their Sessions and Tickets: `restorable` is also true for those Sessions, and `closed` is false for those Tickets and else true when the index resolves the Ticket to `State::Done`.
- [ ] `answer_said`: option `passed` gives `Passed: <text>. Session ended` or `. Ticket closed`, without the `: <text>` when there is none. The card folds as an answered one and is listed with "Show resolved"; it needs no change in `cards_panel.rs`.
- [ ] FORMATS.md "Cards": the option, the reason, which cards pass. UI.md "Decision cards": one paragraph on Passed. CLI.md: `resolved.option` can be `passed`.
- [ ] Run the workspace tests; a test that syncs after ending a Session and expects its question still open is reported before it is changed.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Decision card layout (SP-45), result cards (SP-42), pull request, finding, skill, hook and script cards (they stay), delivering anything to the agent.

## Stop and report when
Standard.
