---
id: SP-02
title: "Ghost pull requests: rows 29 to 34"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: todo
---
## Goal
A Ghost's pull request is opened or a card says why not, and it lists only its own commits and its URL shows for every Ticket in it.

## Read first
Read only these sections. SPEC R-M1 and R-M2 in `docs/plans/2026-12-25-cards-bars-panels-speed/SPEC.md`; rows 29 to 34 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings`.
- `crates/core/src/ghost/pr.rs:L88-318`
> fn own_branch(branch: &str) -> Result<()> {
- `crates/core/src/ghost/director.rs:L120-170`
> pub fn next(state: &State, facts: &Facts) -> Vec<Action> {
- `crates/core/src/ghost/director.rs:L786-888`
>     fn facts(&self, settings: &Settings) -> Result<Facts> {
- `crates/core/src/ghost/director.rs:L915-939`
>     fn card(&mut self, ticket: &str, why: &str) -> Result<()> {
- `crates/core/src/ghost/queue.rs:L58-67`
> /// Whether a run's work is on its branch, checked and reviewed, for another to start from. On a
- `crates/core/src/ghost/queue.rs:L132-155`
>     let mut open = index.ready()?;
- `crates/core/src/ghost/mod.rs:L1010-1060`
> pub fn answer_prompt(card: &Card) -> Option<(String, Vec<String>)> {
- `crates/app/src/ghosts_model.rs:L265-345`
> fn run_row(facts: &Facts, f: &RunFacts, running: usize) -> Option<Row> {
- `crates/cli/src/ghost.rs:L89-106`
>         GhostCmd::List { json } => {
- Pattern: `crates/core/tests/ghost_pr.rs:L699-728`.
> fn a_sibling_added_after_the_shared_pull_request_merged_gets_its_own() {

## Files
- Modify: `crates/core/src/ghost/pr.rs`, `crates/core/src/ghost/director.rs`, `crates/core/src/ghost/mod.rs`, `crates/app/src/ghosts_model.rs`, `crates/cli/src/ghost.rs`
- Test: `crates/core/tests/ghost_pr.rs`
- Docs: `docs/CLI.md` (Ghosts: `list` shows the pull request for every Ticket in it)

## Interfaces
Consumes: `take_back_stop(ws, dirs, settings, Some(ticket))`, `push(repo, branch, commit, was)`.
Produces (SP-03 keeps the signature):
```rust
// ghost/pr.rs, exported from ghost
pub fn pr_of<'a>(state: &'a State, run: &'a Run) -> Option<(u64, &'a str)>;
// ghost/mod.rs
pub(crate) const STOPPED_META: &str = "ghost-stopped";
```
`pr_of` returns the run's own `number` and `pr`, else those of the run named by `with`.

## Tests
All in `crates/core/tests/ghost_pr.rs`, shared branch (`one_pr`) unless said.
- `a_child_the_queue_never_starts_does_not_hold_the_pull_request` (row 29): two sub-Tickets, the second set to a state other than Not Started before its run; until the director is idle, the fake hub holds exactly 1 pull request.
- `a_stopped_sibling_raises_one_card_that_says_so` (row 32): the second sibling stopped mid-build; after 3 more ticks the hub holds 0 pull requests, the second run has exactly 1 card, its meta `type` is `ghost-stopped`.
- `opening_without_a_stopped_sibling_opens_the_pull_request` (row 32): the card answered with option `no`; the second run has `failed == true` and the hub holds 1 pull request.
- `going_on_with_a_stopped_sibling_lets_both_into_one_pull_request` (row 32): the card answered with `yes`; `stop_requests` no longer holds the second ID, and the hub ends with 1 pull request with `with` set on one run.
- `a_shared_branch_after_a_squash_merge_leaves_the_merged_commits_behind` (row 31): method squash, the scenario of the pattern test; `git merge-base --is-ancestor <first run head> origin/<shared branch>` exits 1.
- `a_follower_shows_the_pull_request_of_the_run_it_joined` (row 34): two siblings in one pull request; `pr_of` of the run with `with` set returns the same number and URL as of the leader.

## Steps
Root causes: `coming()` counts a child as still to come although `queue::read` would never start it (row 29). `group_pending` counts a stopped sibling as pending and `open_pr` returns silently (row 32).
- [ ] Write the tests; see the row 29 one fail first.
- [ ] Row 29: `coming` returns false for a child that is not Not Started, has sub-Tickets, or is named in `stop_requests` (by ID or `*`), matching `queue::read`.
- [ ] Row 32: `group_pending` returns a private `enum Group { Ready, Waits, Stopped(String) }`. For `Stopped(sibling)` (stopped, not failed, no card) `open_pr` raises a card on the sibling's run, meta `type` `ghost-stopped`, question "The pull request of {parent} waits for {sibling}, which is stopped. Go on with {sibling}?", options `yes` "Go on" and `no` "Open without it" (effect "Its commits stay on the branch and are reviewed again with the others.").
- [ ] `answer_prompt` maps `ghost-stopped` `yes` to a text "Go on." and `no` to `None`. In `next`, a run with cards and an answer gets `Action::Answer` although a stop names it. When that answer is `Go` for a stopped run, clear `stopped` and call `take_back_stop`.
- [ ] Row 31: in `open_pr`, for a group run with `number == 0` in a squash repository, where a merged run of the group has a `head` that is an ancestor of HEAD but not of `origin/<target>`: fetch the target and `git rebase --onto origin/<target> <that head>`, before the review check, so the new tip is checked and reviewed again. On a conflict abort and `run.fix` with the command, as `restack` does.
- [ ] Row 34: add `pr_of`; use it for `pr` in `run_row` and in `ghost list`.
- [ ] Record in the report: row 30 closed, group steps never run together and `open_pr` pushes only when `reviewed == tip`, a review from the branch's start (`crates/core/src/ghost/pr.rs:L213-218`
>         if run.reviewed != commit {
- `crates/core/src/ghost/queue.rs:L60-67`).
> fn carries(settings: &Settings, run: &super::stage::Run) -> bool {
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
The state file's format (SP-03), the app's Ghost thread (SP-04), who may start (SP-34), result cards (SP-39, SP-40).

## Stop and report when
Standard.
