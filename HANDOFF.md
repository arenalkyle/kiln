# HANDOFF: sub-phase 9A.1 (2026-12-21)

Temporary file: delete it when 9A.1 has landed on `main`. Also delete `.github/workflows/diag-macos.yml` then.

**Local GUI runs (`--smoke`) disrupt the user's PC. Do not run them locally; use CI.**

## Done (local `main`, on top of `7c54317`)

| Commit | What | CI |
|---|---|---|
| `8bd8fed` | Windows 10 ConPTY: early resize dropped; early close hung the UI and left `conhost` spinning | Windows, Linux pass (run 50867617916) |
| `d2455fc` | nextest + config, parallel `--smoke` scenarios, CI, CLAUDE.md, STATUS.md | macOS failed (same run) |
| `752af79`, `6eacdee` | macOS crash-report step (keep), `diag-macos.yml` (temporary) | pushed to `ci/9a.1-diag` |
| next two | index SIGBUS fix; `windows` scenario runs alone; STATUS.md, FORMATS.md | **not pushed, not run in CI** |

Times (Windows, 16 cores): tests 22 s -> 9 s; smoke 54 s -> 20 s (22 s with `windows` alone).

## SIGBUS

**Proven**
- macOS crash reports (runs 50869224333, 50869223475): SIGBUS "pagein past EOF" in SQLite `walIndexAppend`/`walIndex*`, under `kiln_core::index::open_db`, while another thread was in `ftruncate` in `unixLockSharedMemory`. Coordinator's copy of one report: `%TEMP%\claude\s\134372282931\scratchpad\macos-crash-50869224333.txt`.
- Old `open_db` deleted db/-wal/-shm whenever an open failed, and concurrent first opens do fail ("table meta already exists", "database is locked"). The two new tests in `crates/core/tests/index.rs` fail on the old code on Windows and pass with the fix.

**Inferred, not proven**
- That the delete/recreate is what truncated the mapped `-shm` (new db inode, same `-shm` path, second in-process `unixShmNode` takes the DMS lock and truncates). It fits the stacks.
- That Ubuntu's SIGBUS (run 50869113824, `terminals`) is the same bug. Its stack was never read.
- No macOS or Linux run of the fix exists yet.

**Ruled out / unlikely:** two SQLite copies linked (only bundled `libsqlite3-sys`); the new detached pty-close thread (the first crash came before any terminal was closed).

**Fix:** `<db>.lock` held during open; schema create/upgrade in one transaction; damaged or other-version db reset in place (`SQLITE_DBCONFIG_RESET_DATABASE`), never unlinked; busy/IO errors are returned, not "repaired". `rusqlite::Error::SqlInputError` needs its own match arm (`sqlite_error_code()` returns `None` for it).

## Open failures of the `windows` scenario

1. macOS, parallel: `after streaming: ... frames 0` (3 of 12 runs in 50869223475). Theory: the detached window was covered by other processes' windows, so GPUI stopped painting it (`gpui_platform_macos` stops the display link when occluded). Not proven. Fix applied: `needs_the_screen()` runs `windows` alone before the parallel pool. Unverified on macOS.
2. Windows, **running alone**, once (local, after the fix above): `SMOKE FAIL: detach moved the scrolled-up viewport`. **Cause unknown, not investigated.** 1 failure in roughly 40 full runs today. The user may have been using the PC, and other work may have been running. Candidates: reflow or ConPTY repaint from the detached window's resize racing the check; the size re-send in `8bd8fed` (`crates/core/src/terminal/mod.rs`, `resend_size`). Log: `%TEMP%\tmp.rd4kCqOC6M\c\kiln-smoke-logs-26928\windows.log`. Do not add a retry.

## Left

1. Push local `main` to `ci/9a.1-diag` (user/coordinator only; agents never push). `diag-macos.yml` repeats `--smoke` for 45 min on macOS: proof for the SIGBUS and `frames 0` fixes. The normal `ci` run on that branch covers Linux and Windows.
2. Investigate failure 2 above.
3. Delete `diag-macos.yml` and this file; update STATUS.md; land on `main` only with all three OSes green.
4. Then 9A.2 (a `wt/9a.2` branch already exists; not mine, not looked at).

## Build and test state

On the code in the last two commits: fmt, clippy (`-D warnings`), build clean; `cargo nextest run --workspace` 522 passed, 2 skipped, 5 times in a row; doctests none. Smoke (Windows): passed repeatedly except failure 2.

## Also

`conhost` PID 5976 (started 10:05, before this work, parent dead) is still spinning a core. Probably a leftover of the early-close bug. Not started by this agent, so not stopped; ask the user.
