---
id: SP-16
title: "Slow and flaky tests: rows 17, 18"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal

The test suite and smoke run wait less on fixed timers, and the notify and Windows smoke flakes are fixed at their cause or recorded with the evidence.

## Read first

Read only these.

- SPEC.md R-V4 and R-M1; decision 019; lever 4 and 6 in `findings/05-minors-speed.md`; rows 17 and 18 in `findings/06x-to-run-1.md`.
- `crates/core/src/terminal/mod.rs` L226-229 and L303-353 (`watch_run`), L820-860 (`TerminalService`); `crates/core/src/terminal/run_screen.rs` L21-22, L258-262, L378-390.
- `crates/core/tests/terminal_run_screen.rs` L100-125, `crates/core/tests/typed_session.rs` L45-95.
- `crates/app/src/terminal_area/poll.rs` L138-360.
- `crates/app/src/e2e/notify.rs` L92-150 (`Setup::print`), `crates/app/src/e2e.rs` L267-300 (`wait_for_or`), `crates/app/src/smoke/windows.rs` L20-200.
- Pattern: `TerminalService::with_scrollback`.

## Files

- Modify: `crates/core/src/terminal/mod.rs`, `terminal/model.rs`, `terminal/run_screen.rs`
- Modify: `crates/app/src/terminal_area/poll.rs`, `crates/app/src/terminal_area.rs`, `crates/app/src/smoke/mod.rs`
- Modify: whatever one file each flake's cause lies in
- Test: `crates/core/tests/terminal_run_screen.rs`, `crates/core/tests/typed_session.rs`, `crates/app/src/e2e/notify.rs`

## Interfaces

- Consumes: nothing.
- Produces:

```rust
// core terminal
pub struct RunTimers { pub confirm_within: Duration, pub idle_check_every: Duration }  // Default: 10 s, 5 s
impl TerminalService { pub fn with_run_timers(timers: RunTimers) -> Self; }            // default scrollback
// TermModel: pub(super) confirm_within: Duration, CONFIRM_WITHIN unless set at spawn
// app TerminalArea
pub(crate) fn set_poll_every(&mut self, every: Duration);                              // start_polling reads it each round
```

## Tests

- `a_silent_run_gives_the_shell_back` (R-V4): the existing test on `with_run_timers` of 1 s and 200 ms; both cases reach screen epoch 2 with the line `shell`.
- `the_run_timers_are_ten_and_five_seconds` (R-V4): `RunTimers::default()` in the same file, then `confirm_within` 10 s and `idle_check_every` 5 s.
- `session_events_are_read_every_two_seconds` (R-V4): in `poll.rs`, `POLL_EVERY`, then `Duration::from_secs(2)`; a new `TerminalArea` uses it.
- `a_shell_left_by_its_agent_ends_the_session_and_is_not_the_agent` (R-V4): the stand-in waits for a flag file instead of 6 s; the test sees `Running`, creates the file, then sees `Exited`, the shell alive and `agent exited` in the log.
- `a_line_typed_into_a_new_shell_is_run` (row 17): in `e2e/notify.rs`, the reproduction of the cause found; `new_tab` then `print` at once, then the mark is on screen and no signal is unread. Rename it if the cause is another.

## Steps

- [ ] Root cause of row 17: not known from reading. Collect failures (`gh run list --workflow ci --status failure --limit 60`, then `gh run view <id> --log-failed`, keep lines with `timed out waiting for`); the message of `Setup::print` shows phase, unread signals and screen. First candidate to check: `new_tab` returns before the shell's prompt, so a line typed at once is lost or mangled. Write the reproduction, see it fail (a loop of runs is fine), fix the cause in the harness or the code.
- [ ] Root cause of row 18: the GUI smoke never runs on this PC, so use the same logs and keep the `fail` messages of `detached_windows` (`drag-out moved`, `viewport moved`); they print top line, offset, history and size. A changed size points at the resize of the new window (ConPTY repaints), a history of 20000 at the scrollback cap. Fix only what the evidence shows.
- [ ] A flake with no log and no reproduction gets no change: record what was searched in the report, as the reason row 17 or 18 has no test. Never add a retry or lengthen a timeout.
- [ ] Add `RunTimers`, see the two core tests fail, then pass.
- [ ] Replace the `ping -n 7` and `sleep 6` stand-in: PowerShell `while (-not (Test-Path '<flag>')) { Start-Sleep -Milliseconds 100 }` run by `powershell -NoProfile -Command`, elsewhere `sh -c` with `while [ ! -e "<flag>" ]; do sleep 0.1; done`.
- [ ] Add `poll_every` and set it to 250 ms in `smoke/mod.rs` before a scenario runs. The e2e tests keep 2 s on their virtual clock.
- [ ] Note in `findings/SP-16-notes.md` the seconds each changed test took before and after.
- [ ] Last: `cargo nextest run -p kiln-core -j 4` and `-p kiln-app -j 4`, clippy and fmt pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Workflow files and sharding (SP-15). The wall-clock layout test. Timeouts of `.config/nextest.toml` and the e2e harness.

## Stop and report when
Standard.
