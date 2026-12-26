---
id: SP-34
title: A yes on a parent covers its tree
kind: code
repo: kiln
model: sonnet
depends_on: [SP-05]
base_sha:
status: done
---
## Goal
A Ready Ticket anywhere below an allowed parent starts, and one moved in by an agent asks first.

## Read first
Read only these sections. SPEC R-G6; decisions 023 and 030.
- `crates/core/src/ticket/agent_ready.rs:L43-301`
> /// What a yes covers. The body and the other fields of the Ticket are not part of it.
- `crates/core/src/ghost/queue.rs:L1-3`
> //! What Ghosts may start on: Tickets the user allowed, that nothing blocks and whose repository
- `crates/core/src/ghost/queue.rs:L110-194`
> pub fn read(
- `crates/core/src/ticket/id.rs:L62-95`
>         Self::from_parts(prefix, path).map_err(|_| invalid(text))
- `crates/cli/src/tickets.rs:L116-128`
> /// `agent-ready` asked for from a Session: the user is asked instead (ADR-0020).
- `crates/cli/src/tickets.rs:L240-250`
>         println!("repo:     {value}{from}{unknown}");
- `crates/cli/src/tickets.rs:L432-497`
>         .map(|b| lenient_id(s, b))
- `crates/app/src/sidebar.rs:L925-935`
>         let (dirs, ws, ticket) = (self.dirs.clone(), self.ws.clone(), d.ticket.clone());
- `docs/CLI.md:L55-65`
> ## Repository and agent-ready
- Pattern: the tests of `crates/core/src/ticket/agent_ready.rs`.

## Files
- Modify: `crates/core/src/ticket/agent_ready.rs`, `crates/core/src/ticket/mod.rs` (export), `crates/core/src/ghost/queue.rs`, `crates/cli/src/tickets.rs`, `crates/app/src/sidebar.rs`
- Test: `crates/core/src/ticket/agent_ready.rs`, `crates/core/tests/ghost_director.rs`, the CLI tests for `update`
- Docs: `docs/CLI.md`, `docs/FORMATS.md`, `docs/adr/0021-ghost-sessions.md`, `docs/phases/58-ghost-director.md`

## Interfaces
Consumes: the merged queue of SP-04 (every Not Started Ticket is considered).
Produces (PLAN.md Interfaces; SP-40 reads it):
```rust
// SP-34 ticket/agent_ready.rs
pub(crate) fn allowed_by(dirs: &Dirs, ws: &Workspace, index: &Index, ticket: &Ticket,
    repos: &[Repo]) -> Option<TicketId>;
```
Also:
```rust
pub struct GhostState { pub repo: Option<(String, TicketId)>, pub allowed: bool, pub by: Option<TicketId> }
pub fn cover_moved(dirs: &Dirs, ws: &Workspace, ticket: &Ticket) -> Result<()>; // the user moved it
// Grant gains: covers: BTreeMap<String, String>   // ID -> created; serde default, not compared
```
`allowed_by` returns the Ticket itself when its own yes holds, else the nearest Ticket above with a valid yes that covers it: its ID continues that ID (`kiln-7.2.1` below `kiln-7`) or `covers` names it with the same `created`. The Ticket's effective repository and folder must equal those of that yes.

## Tests
In `agent_ready.rs` unless said.
- `a_yes_on_a_parent_covers_child_and_grandchild_also_added_later` (R-G6): yes on `kiln-1`, then `kiln-1.1` and `kiln-1.1.1` created; `allowed_by` of both is `Some(kiln-1)`.
- `a_new_yes_covers_tickets_that_were_already_below` (R-G6): `kiln-2` with parent `kiln-1` before the yes: `Some(kiln-1)`; moved below after the yes: `None`.
- `a_ticket_below_with_another_repository_is_not_covered` (R-G6): child of the allowed parent naming a second repository: `allowed_by` is `None`.
- `an_old_yes_counts_for_the_tree` (R-G6): a stored grant without `covers`; `kiln-1.1` is `Some(kiln-1)`.
- `the_queue_takes_an_unlabelled_descendant_and_not_its_parent` (R-G6), director tests: yes on `kiln-1` with child `kiln-1.1`, child of that `kiln-1.1.1`; `queue::read` `ready` is exactly `["kiln-1.1.1"]`.
- `taking_the_label_off_the_parent_starts_nothing_new` (R-G6), director tests: with `kiln-1.1` running, remove the label of `kiln-1`; the running step ends and is recorded, and `kiln-1.2` gets no run.
- `an_agent_moving_a_ticket_in_raises_one_card` (R-G6), CLI: with `KILN_SESSION` set, `update kiln-2 --parent kiln-1` twice: exactly 1 open agent-ready card for `kiln-2`, and it is not allowed.
- `the_user_moving_a_ticket_in_covers_it_at_once` (R-G6), CLI: without `KILN_SESSION`, the same move: `is_agent_ready` of `kiln-2` is true, and its labels are unchanged.

## Steps
- [ ] Write the tests; see them fail.
- [ ] Add `allowed_by`. `is_agent_ready`, `is_agent_ready_with` and `ghost_state` answer through it, so the director, merge, phone and `kiln show` follow without edits.
- [ ] `allow_agent_ready` and `answer_agent_ready` fill `covers` with every descendant whose ID does not continue the Ticket's, via `index.children` recursively. `cover_moved` adds the moved Ticket and its descendants to the nearest allowed ancestor's `covers` when the repository matches.
- [ ] `queue::read`: replace the own-label condition with `allowed_by`. A Ticket with sub-Tickets is still no unit of work; change the module comment to say each sub-Ticket is covered by a yes above.
- [ ] `kiln update --parent` that changes the parent to a tree with a yes: outside a Session call `cover_moved`; inside one, if not covered, `request_agent_ready`.
- [ ] `kiln show` names the Ticket whose yes counts ("allowed by kiln-1", `--json` `allowed_by`); the sidebar shows "Allowed by kiln-1" beside the Ghost toggle for a covered Ticket, muted.
- [ ] Decision 038: `switch_agent_ready` (the sidebar switch) keeps a switched-off covered Ticket and its tree away through `ghost_off` in `ticket_prefs.json`; only the user's yes on that Ticket clears it. Tests: `a_sub_ticket_switched_off_keeps_its_tree_away_until_it_is_switched_on`, `only_the_users_yes_lifts_a_switched_off_sub_ticket`, `a_ticket_moved_into_a_tree_and_out_of_a_switched_off_part_is_not_covered`, `a_sub_ticket_switched_off_while_running_starts_no_further_step` (director), the app test in `e2e/ticket_repo.rs`.
- [ ] Update the docs.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
One card per tree (SP-40), Ghost settings (SP-35, SP-36). The app has no way to change a parent; do not add one.

## Stop and report when
Standard.
