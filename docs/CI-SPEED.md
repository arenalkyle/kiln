# CI and rebuild speed

Plan to cut CI and agent-loop time by 50-75%. Change 1 is applied; the rest is analysis only.

**[M]** measured, **[E]** estimate. Times are minutes unless marked.

## Short answers

- **Biggest cause:** every Windows job on the self-hosted runners rebuilds everything. The workspace clean step deletes `target/` (see 1 below). It is a one-line fix.
- **50%:** reachable for Windows runner-minutes (about 60% [E]) and for slow or loaded runs (8.8 to about 3.5 [E]). On the median green run (5.1 wall) it is not proven: macOS then limits the run.
- **75%:** not reachable with the full matrix. A hosted macOS job spends about 1.9 on checkout, cache restore and compile before the first test [M].
- **Does splitting `app` help?** Not CI. Locally only a little, and only for edits in the parts moved out (see "Rebuild cost").

## Baseline [M]

Basis: the last 40 successful or failed `ci` runs, 11 `spike` runs and 5 `package` runs, to 2026-12-24.

| Workflow | Green wall, median / max | Red wall, median / max |
| --- | --- | --- |
| `ci` | 5.1 / 11.6 (n 22) | 6.2 / 7.8 (n 18) |
| `spike` | 5.5 / 15.3 (n 10) | 9.8 (n 1) |
| `package` | 5.4 / 6.1 (n 5) | none |

One later run of the plan's pull request took 8.8, all of it in the Windows test job.

| Job | Runner | Run, median / max | Queue, median / max | Main steps, median |
| --- | --- | --- | --- | --- |
| lint Windows | self-hosted | 2.5 / 3.6 | 0.0 / 3.9 | clippy 2.1 |
| lint Ubuntu | self-hosted | 0.3 / 2.5 | 0.0 / 1.1 | clippy 0.2 |
| lint macOS | hosted | 1.1 / 2.1 | 0.1 / 0.4 | cache 0.2, clippy 0.5 |
| test Windows | self-hosted | 5.0 / 7.7 | 0.0 / 3.0 | nextest 4.2, doctests 0.4 |
| test Ubuntu | self-hosted | 1.5 / 4.1 | 0.0 / 0.0 | nextest 1.1, doctests 0.1 |
| test macOS | hosted | 4.5 / 6.6 | 0.1 / 0.4 | cache 0.7, nextest 3.1 |
| smoke build Windows | self-hosted | 3.3 / 5.0 | 0.0 / 4.5 | build 2.9 |
| smoke Windows | hosted | 0.6 / 1.6 | 0.0 / 0.1 | smoke 0.5 |
| smoke Ubuntu | self-hosted | 0.9 / 2.4 | 0.0 / 0.0 | build 0.4, smoke 0.4 |
| smoke macOS | hosted | 2.4 / 5.0 | 0.1 / 0.1 | cache 0.6, build 0.8, smoke 0.6 |
| spike Windows | self-hosted | 3.4 / 3.9 | 2.2 / 11.9 | clippy 1.2, build 1.8 |
| spike Ubuntu | self-hosted | 3.1 / 5.7 | 0.0 / 4.2 | clippy 1.4, build 1.3 |
| spike macOS | hosted | 2.7 / 6.3 | 0.1 / 0.8 | |

- Last job to finish in `ci`: Windows test 28 of 40, macOS test 9.
- Windows and Linux jobs run on self-hosted runners, except Windows smoke. macOS and Windows smoke are GitHub-hosted.
- Compiled crates per job: Windows self-hosted 470 to 556 (everything); Linux self-hosted 0 to 10; macOS hosted 4 or 5 (`rust-cache` hit, a partial key when `Cargo.lock` changed).
- Windows test run alone: 52 to 91 s normally, 185 s with 17 slow tests under load (cause inferred).
- macOS test run: 130 to 216 s. Summed test time 452 s, of which the `kiln-desktop` binary 275 s; the slowest tests take 10 to 22 s each.

## Changes, in order

| # | Change | Saving | Basis | Effort | Risk |
| --- | --- | --- | --- | --- | --- |
| 1 | Keep `target/` on Windows runners | Windows runner-minutes per run 10.8 to about 4.4; test 5.0 to about 2.7, lint 2.5 to about 0.5, smoke build 3.3 to about 1.2 | cause [M], times [E] | minutes | low |
| 2 | Keep the test job green | one 6 to 7 minute rerun per red push; 6 of 6 pushes were red | [M] | hours | low |
| 3 | Keep other load off the Windows runners during CI | up to 1.5 of Windows test time | [E] from 91 s against 185 s | a rule | less parallel work |
| 4 | Shard the macOS test job | macOS test 4.5 to about 3.3 (2 shards), 2.9 (3) | [E] | half a day | more hosted jobs, two screenshot artifacts to merge |
| 5 | Shorten the slowest e2e tests, fix flaky ones | 0.3 to 0.7 of macOS and Windows test run; avoids reruns | [E] | days | tests must keep what they prove |
| 6 | Agent loop (below) | hours per run of the plan | [M]/[E] | about a day | low |
| 7 | Move gpui-free modules out of `app` (ADR-0026) | 10 to 30 s on edits of those modules; nothing on CI | [E] | 1 to 2 days | conflicts with open branches |

### 1. Windows loses `target/`

The clean step runs `git clean -ffdxq -e /target/` in Git Bash. Git Bash turns an argument that starts with `/` into a Windows path, so git receives an exclude for a folder inside the Git installation, and `-x` deletes the real `target/`.

Evidence [M]:
- Reproduced in a scratch repository: the dry run lists `target/` for removal with `-e /target/`, and keeps it with `-e target/`.
- Of 136 jobs sampled on the Windows runners, 130 compiled over 300 crates. All 5 that compiled under 50 were `package` jobs, whose build folder is outside the checkout.
- The same steps on Linux compile 0 to 10 crates.

Fix: `-e target/` in every clean step of `ci.yml`, `spike.yml` and `package.yml`. It also stops `ci` deleting `spike/target/` and `spike` deleting `target/`. Applied; the saving is not yet measured.

Trade-off: the three runners keep a `target/` each, up to the existing 30 GB cap each, so up to about 90 GB of disk.

The estimate rests on Linux warm builds and on 12.5 s local incremental builds; Windows linking is slower, and a change to `Cargo.lock` or the toolchain still compiles from cold.

### 2. Red runs

All six pushes of the run branch before the pause failed, mostly screenshot baselines on macOS and Linux, also Unix-only tests. The next pull request run failed 16 tests on each of macOS and Ubuntu.

- Refresh the baselines in one go from the CI artifacts, once per batch of UI changes, after looking at them.
- Open the pull request early, so Unix-only failures show per batch and not at the end.

### 4. macOS shards

`cargo nextest run --partition hash:N/M` in a macOS matrix (first `count`, which shards inside each test binary; on run 51721934667's test times the slowest of three shards sums to 311 s of test time with `count`, 286 s with `slice` and 268 s with `hash` [E]); doctests and the screenshot upload once per shard or in the first. Each shard repeats about 1.9 of setup and compile, so more than 3 shards gain little. A second option, more test threads on the 3-core runner, is not proposed: it risks timing failures.

### 5. Flaky and slow tests

Known, unfixed or unconfirmed: the live card session and shell test (also failed on macOS and Ubuntu), the notify and CDP tests, the e2e scroll race (failed on Windows), the smoke check that detaching keeps the scrolled viewport, and the wall-clock test that places two hundred tickets within one frame. Fix causes; never add retries.

## Already in place

`debug = "line-tables-only"` for dev and test (clean build 369 to 239 s, target 12.5 to 6.1 GB [M]); CI only on pull requests, `main` and by hand; newer runs cancel older ones; documents-only changes skip `ci`; `spike` runs only for `spike/`; `rust-cache` on hosted runners; sccache locally (73% hits).

Draft pull requests skip the macOS test shards (about 3 min of wall time per draft push). They run when the pull request is marked ready, on pushes to `main` and by hand. The trade-off: a break only on macOS shows later. macOS lint and smoke still run on drafts.

Windows builds once: the `test (windows-latest)` job builds the smoke binaries after its tests, from the same `target/`, and no separate build job runs beside it. Its effect on wall time is not measured yet.

The `spike` clean step on self-hosted runners wipes `spike/target` when it is over 10 GiB.

## Looked at and not proposed

- **`rust-lld`:** nothing measurable on top of line tables [M].
- **sccache in CI:** not needed once `target/` survives.
- **Merging lint into test:** saves a setup, lengthens the longest chain.
- **One shared local target folder:** a second build waits for the first [M].
- **Splitting `core`:** it is the larger crate (77k lines with its tests in the source) but compiles in about 20 s cold [E] from CI logs. Its 25 integration test binaries, and 43 across the workspace, each link separately; merging them per crate is worth measuring after change 1.

## Trade-offs for the user (none applied)

| Option | Saves | Loses |
| --- | --- | --- |
| Windows lint and test on hosted runners | less load on the self-hosted runners | cold cache restore; times not measured |

## Rebuild cost

| Crate | Source lines | Integration test binaries |
| --- | --- | --- |
| `core` | 77.2k | 25 |
| `app` | 72.3k (e2e 11k, smoke 3k) | 0 |
| `cli` | 4.5k | 12 |
| `hook` | 1.5k | 6 |

- Heavy dependencies: `gpui` (about 1.5 minutes of a cold Windows build, from log timestamps), `gpui-component` with `syntect`, `wry` and `tao`, `rusqlite` with bundled SQLite, two versions of the `windows` crate. No `cargo build --timings` data exists.
- A cold build follows a change to `Cargo.lock`, the toolchain or the profile. An edit in `core` rebuilds `core`, `app` and `cli`. An edit anywhere in `app` rebuilds all of `app` (incrementally), and its e2e tests live in the same binary.
- Module graph of `app`: **37 modules (about 41k lines) form one dependency cycle** (terminal area, settings, panels, sidebar, phone and others). `terminal_view` and `find_bar` form a second.
- Only about 5k of 67k non-test lines can move out today without untangling: the `cards`, `status_bar`, `ghosts`, `tickets` and `warnings` models, `panel_sides`, `chips`, `diff_poll` and `console` (about 4.3k without `webview`). See [ADR-0026](adr/0026-app-model-crate.md).
- Splitting the gpui side means breaking that cycle first. It might cut app incremental time by 30 to 50% [E, a guess]. It needs days of design and its own ADR. Measure after phase 66 before deciding.

## Agent loop

From session records of 12-21 to 12-24 (hours summed over parallel agents, permission waits included): polling loops 52 h, `gh run watch` and `view` 20 h, nextest 11 h, chained full sets 9 h. Polling had largely stopped by the end.

| Change | Saving | Basis |
| --- | --- | --- |
| Anything over 150 s starts in the background and waits for the notice | 620 foreground calls were cut off at 180 s | [M] |
| One targeted-check script (fmt, clippy `-p`, nextest `-p`); the builder hands the reviewer the command and result; full set once per merge batch | part of 2.5 h of nextest in 3 h | [E] |
| Log slot wait and run time in the cargo wrapper | measurement only; slot waits are unknown | |
| Stop the command-rewriting hook clashing with auto mode (user's setting) | about 40 agent-minutes per 3 h; 76 failed calls | calls [M], time [E] |
| Briefs carry the file list, integration points and tests already failing at the base commit | fewer searches and repeat triage | [E] |
| Keep other load off the Windows runners while CI runs | change 3 | [E] |

## Phases

Each sub-phase records its before and after times in this file.

### 65: stop the waste

- **65.1** Change the exclude in all clean steps (change 1).
  - [x] Two consecutive runs on the same Windows runner: the second compiles fewer than 50 crates (runs 51710275450 and 51711905776: the second compiled 4 in test, 0 in lint, 3 in smoke build).
  - [ ] Target: Windows test under 3.0, lint under 1.0, smoke build under 1.5. After (run 51711905776) [M]: test 3.3 (not met), lint 0.7, smoke build 1.1.
  - First run with the new exclude (51706046333): Windows test compiled 596 crates, lint 59, smoke build 62. The last job on the test job's runner was a `spike` job with the old exclude, which had removed `target/`. Each clean step now logs the size of `target/`.
- **65.2** Screenshot baselines refreshed and Unix-only failures fixed (change 2); targeted-check script, slot log, brief rules (changes 3 and 6).
  - [x] One green `ci` run on all three systems (run 51706046333).
  - [x] The script runs all three checks for a named crate and exits non-zero on any failure (tried with a stand-in cargo).
  - [ ] Target: no cargo call cut off at 180 s in a run of the plan.
  - Before: the last red run had 16 screenshot mismatches each on macOS and Ubuntu (test run 275 and 108 s); baselines updated since; confirmed green by run 51706046333.
  - Script: `.github/scripts/check.sh`, which times each check; loop rules in [the phase rules](phases/README.md#agent-loop). Slot wait is not logged: the wrapper is outside the repo.

### 66: the test tail

- **66.1** Shard the macOS test job (change 4).
  - [x] The shards together run the same test count as before (589 + 573 + 552 = 1714).
  - [ ] Target: each macOS test job under 3.3. Not met.
  - 3 shards with `--partition count:N/3`. Before (run 51707724041): one job 8.3, of which compile 2.4 and 1714 tests 4.6; run wall 8.4.
  - After [M]: run 51710275450 shard jobs 5.3, 5.0, 5.6, run wall 5.7; run 51711905776 shard jobs 5.0, 5.7, 4.3, run wall 5.8. Compile per shard 97 to 151 s, tests 68 to 118 s.
  - The rust cache key only partly matched (65 crates compiled on `main` run 51708893305), as a failed job saves no cache. The compile should drop once a green `main` run saves one [E].
  - Build once and share (`cargo nextest archive`): not done. The shards already compile at the same time, so one build job in front of them adds its upload, their start and their download to the wall: about 6.6 against 5.7 for the slowest path [E]. It would cut macOS runner time from about 15 to 11 minutes a run [E].
  - A macOS screenshot failure on `main` (51708893305) came from the e2e shell keeping the spawn width of 100 columns in a 94-column terminal: its line editor overwrote six characters of the echoed launch line. The Session shell of the e2e tests now runs without a line editor.
  - No doctest exists (run 51707724041 ran 0), so the doctest step is gone; the lint job fails on a fenced block in a doc comment. An indented block would slip past it; local full checks still run doctests.
- **66.2** Slow and flaky tests (change 5).
  - [ ] No retries added, no test removed or weakened without the user's agreement.
  - [ ] Each listed flaky test has a named cause and fix, or stays listed.
  - [ ] Target: median green `ci` wall 3.3 or less over ten runs.

### 67: smaller rebuilds (after ADR-0026 is accepted and open branches are merged)

Gate (ADR-0030): the time from a model edit to its test result, before and after the first batch of moves. At half or less (after x 2 <= before), `ticker_model`, `terminal_header` and `writes` move too; otherwise no more modules move and the moved ones stay.

- **67.1** Create the crate and move the first batch of eleven modules: the `cards`, `tickets`, `ghosts`, `status_bar` and `warnings` models, `panel_sides`, `chips`, `diff_poll`, `console`, `result_view` and `wide_view`.
  - [ ] The crate has no `gpui` dependency; the dependency-direction test covers it.
  - [ ] Test count unchanged.
- **67.2** Time the same edit again and apply the gate.
  - [x] Time before any move recorded (table below).
  - [ ] Time after the first batch recorded.

The edit changes one constant in `cards_model`, outside its tests, on a warm build. Each time is the wall clock from the start of the command to its result [M], with 4 build jobs, 4 test threads, below-normal priority and no other build or CI job on the machine. Median of five.

| When | Commit | Machine | Command | Times (s) | Median (s) |
| --- | --- | --- | --- | --- | --- |
| Before the moves | `c8ccd58` | Windows 10, 16 threads | `cargo nextest run --locked -p kiln-app cards_model` | 11.734, 11.646, 11.601, 11.582, 11.515 | 11.601 |

## Expected result [E]

| Measure | Now [M] | After 65 | After 66 |
| --- | --- | --- | --- |
| Green wall, median | 5.1 | about 4.5 | about 3.0 to 3.3 (35 to 40% less) |
| Loaded or slow run | 8.8 to 11.6 | about 5 | about 3.5 (60 to 70% less) |
| Windows runner-minutes per run | 10.8 | about 4.4 | about 4.2 |

For the user's example of 10 minutes: 3 to 4 looks reachable, 2.5 does not without a trade-off above.
