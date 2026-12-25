---
id: SP-04
title: "Ghost state in the app: rows 66, 68 to 71, 74"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-03]
base_sha:
status: done
---
## Goal
The app's Ghost state stays truthful: errors stay, quitting never blocks, dead runs are marked, idle costs little, and a stop of all holds.

## Read first
Read only these sections. SPEC R-M1 and R-M2; rows 66, 68 to 71 and 74 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings`; `docs/UI.md`, section "Ghosts panel".
- `crates/app/src/terminal_area/ghosts.rs:L37-210`
> const TICK: Duration = Duration::from_secs(1);
- `crates/app/src/terminal_area/ghosts.rs:L213-358`
>     fn read(
- `crates/app/src/terminal_area/ghosts.rs:L496-501`
>     pub(super) fn shutdown(&mut self) {
- `crates/core/src/ghost/queue.rs:L110-194`
> pub fn read(
- `crates/core/src/index/query.rs:L135-150`
>         self.select(&sql, &args)
- `crates/app/src/background.rs:L168-207`
> /// The Quit action: ends everything, after asking about what is unsaved or still works.
- `crates/app/src/close_prompt.rs:L263-283`
>     /// At `if self.ask_all_unsaved(cx)`: An edit may have begun while the processes were read.
- `crates/app/src/ghosts_panel.rs:L353-382`
>         let body = div()
- Pattern: `the_thread_directs_while_on_and_lets_go_when_quitting` in `crates/app/src/terminal_area/ghosts.rs`.

## Files
- Modify: `crates/core/src/ghost/queue.rs`, `crates/app/src/terminal_area/ghosts.rs`, `crates/app/src/ghosts_panel.rs`, `crates/app/src/background.rs`, `crates/app/src/close_prompt.rs`
- Test: `crates/core/tests/ghost_director.rs`, `crates/app/src/terminal_area/ghosts.rs`, `crates/app/src/e2e/ghosts.rs`
- Docs: `docs/UI.md` (Ghosts panel)

## Interfaces
Consumes (SP-03): `load_runs`, `load_state_of(dirs, ws) -> Result<(State, Vec<Run>)>`, `stop_requests(dirs, ws)`, `request_stop(dirs, Some(ws), ticket)`.
Produces (SP-05 builds on the worker loop; SP-28 and SP-36 edit the panel after this):
```rust
enum Command { Start(String, flume::Sender<Result<(), String>>), Stop(String), Dismiss, Quit }
impl Host { fn begin_shutdown(&mut self); fn ended(&self) -> bool; }
struct LogCache { stamp: Option<(u64, SystemTime)>, lines: Vec<Value> }
impl LogCache { fn read(&mut self, dirs: &Dirs) -> (&[Value], bool); } // true: read again
```

## Tests
- `a_blocked_ticket_is_held_and_covered_by_a_stop_of_all` (row 66), core tests: allowed `kiln-2` blocked by allowed `kiln-1`, no parent; `queue::read` gives `held["kiln-2"] == "kiln-1"`; after `request_stop(dirs, None, "*")` and `take_back_stop` of `kiln-1`, `stop_requests` contains `kiln-2`.
- `a_run_left_working_is_marked_lost_with_ghosts_off` (row 70), app unit: a saved run with `running: true`, Ghosts off; after one tick the saved run has `running == false` and `lost == 1`, and no process was started.
- `an_error_stays_until_it_is_closed` (row 71), app unit: a failing Stop, then 3 ticks: `error` is the same text each time; after `Dismiss` it is `None`.
- `the_log_is_read_again_only_when_it_changed` (row 69), app unit: two reads of an unchanged `ghosts.log` give `true` then `false`; after one appended line `true`.
- `quitting_returns_at_once_while_a_step_ends` (row 68), e2e: a director whose step ignores the stop for 2 s; `quit_now` returns in under 100 ms, the app has not quit; once the step has ended and the clock advanced, it has.
- `starting_a_ticket_that_is_not_allowed_changes_no_stop` (row 74), app unit: stop file holds `*`, Start of a Ticket without the yes: the answer is `Err("<id> is not allowed for Ghosts")` and the stop file is unchanged.

## Steps
Root causes: `queue::read` starts from `index.ready()`, which leaves out blocked Tickets (row 66); a director, which alone raises `Lost`, is made only with Ghosts on (row 70); `error` is a local of one tick (row 71); `Host::shutdown` waits on the UI thread (row 68).
- [ ] Write the tests; see them fail.
- [ ] Row 66: `queue::read` considers every Not Started Ticket, so `stacked` puts blocked ones in `held`.
- [ ] Row 70: make the director also when this Workspace has a saved run with `running`. Launch, pull requests and watching stay gated by `on`.
- [ ] Row 71: the worker keeps the error. It goes on the next successful Start or Stop, on the next tick that acted without an error, or on `Dismiss`; a dismissed text is not shown again until a tick has gone without it. The panel's error line gets a close button (tooltip "Close", `HIT_TARGET`).
- [ ] Row 69: read the log through `LogCache`; advance the snapshot's `now` only while a row has a `since`, so an idle panel is not repainted.
- [ ] Row 68: `quit_now` calls `begin_shutdown` on every host; while one has not ended it returns, keeps the window responsive with a line "Ending Ghosts..." where the close prompt draws, looks every 100 ms, and quits when all have ended or after `QUIT_WAIT`. A second Quit ends at once. `Target::Quit` in `close_now` goes through `quit_now`.
- [ ] Row 74: the worker's Start answers the error above, via `is_agent_ready`, before `take_back_stop`.
- [ ] Update `docs/UI.md`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Panel width (SP-28), the Ghosts switch and model selectors (SP-36), the CLI (SP-05), the tree rule (SP-34).

## Stop and report when
Standard.
