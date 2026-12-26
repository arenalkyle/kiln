---
id: SP-15
title: "CI at 240 s: macOS shards, Windows jobs, row 19"
kind: config
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal

A ready pull request's `ci` run takes 240 s or less with the same tests on every system, and `spike/target` is capped.

## Read first

Read only these.

- SPEC.md R-V2 and R-V4; decision 019; `findings/05-minors-speed.md` levers 1 and 3; row 19 in `findings/06i-ci.md`.
- `.github/workflows/ci.yml` L125-246 (test), L348-430 (the two Windows smoke jobs); `.github/workflows/spike.yml` (clean step).
- `.config/nextest.toml`, `docs/CI.md` L1-20, `docs/CI-SPEED.md` L48-95.

Run 51721934667, for orientation: wall 301 s; macOS test steps 125, 213 and 136 s; Windows test step 215 s beside a 157 s smoke build; the slowest macOS job also spent 59 s restoring its cache, and its test step includes compiling. `--partition count:N/3` shards by count inside each test binary.

## Files

- Modify: `.github/workflows/ci.yml`, `.github/workflows/spike.yml`
- Modify: `docs/CI.md`, `docs/CI-SPEED.md`
- Create: `findings/SP-15-notes.md` (in the plan folder)

## Interfaces

- Consumes: nothing.
- Produces: job names unchanged except that `smoke build (windows)` goes; artifacts `e2e-Windows` and `smoke-windows` keep their names. For SP-47: `findings/SP-15-notes.md` with the run ids, wall seconds and test counts before and after.

## Tests

- `macos_shards_by_slice` (R-V2): `grep -c -E "partition (slice|hash):" .github/workflows/ci.yml`, then `1`, and no `count:` left.
- `windows_builds_smoke_from_the_test_job` (R-V2): `grep -c "smoke-windows-build" .github/workflows/ci.yml`, then `0`; `grep -c "needs: test-windows" .github/workflows/ci.yml`, then `1`.
- `spike_target_is_capped` (row 19): `grep -c "10485760" .github/workflows/spike.yml`, then `1`.
- `workflows_parse` (R-V2): load both files with `python -c "import yaml,sys;[yaml.safe_load(open(f,encoding='utf-8')) for f in sys.argv[1:]]"`, then exit 0 (if PyYAML is absent, say so and rely on the run GitHub accepts).
- `no_system_loses_a_test` (R-V2): from the run logs, the "tests run" count of nextest's Summary line: Windows and Ubuntu after equal or exceed before; the sum of the three macOS shards is at least 1714 and at least the before sum.

## Steps

- [ ] Predict the shard split before editing: from the logs of the three macOS test jobs (`gh run view <id> --job <job> --log`), take each test's printed seconds, then apply `slice` (round robin over all tests in list order) and `hash` to the list from a local `cargo nextest list --workspace`. Use `slice:N/3` unless `hash:N/3` predicts a lower slowest shard. The script stays in a scratch folder.
- [ ] In `ci.yml` replace `count:` with the chosen kind.
- [ ] Levers 1 and 3: take `windows-latest` out of the `test` matrix and add job `test-windows`, named `test (windows-latest)`, with the same routing and steps. After the screenshot upload it runs `cargo build --workspace`, copies the five files and uploads `smoke-windows`, each of those steps with `if: ${{ !cancelled() }}`. Delete `smoke-windows-build`; `smoke-windows` gets `needs: test-windows` and `if: ${{ !cancelled() }}`, so it still runs after a red test.
- [ ] In `spike.yml`, after `git clean` in the clean step, remove `spike/target` when `du -sk spike/target` is over 10485760 KiB, logging the size as `ci.yml` does.
- [ ] Update `docs/CI.md` (job table) and `docs/CI-SPEED.md` (shard kind, one Windows build, the spike cap).
- [ ] Write into `findings/SP-15-notes.md` the commands for the orchestrator, one run at a time (a newer run on a ref cancels the older): push `base_sha` to `ci/speed-before` and the change to `ci/speed-after`; `gh workflow run ci.yml --ref <branch>` twice each, the second run being the warm one; then `gh api repos/{owner}/{repo}/actions/runs/<id>/jobs` for job and step times. A manual run includes the macOS tests, which a draft pull request skips. Also `gh workflow run spike.yml --ref ci/speed-after`.
- [ ] Acceptance by the orchestrator, written in the same notes: wall of the warm after-run is below the before-run; the Windows path, start of `test (windows-latest)` to end of `smoke (windows-latest)`, is 240 s or less; counts hold. If the Windows path is longer than before or over 240 s, restore the separate build job (keep the shard change and the cap) and report the figures.
- [ ] Last: the five checks pass, the fifth after the orchestrator's runs.

## Gate
The checks under Tests. No cargo gate: no Rust changes.

## Report
Standard.

## Out of scope

Test code and timeouts (SP-16). `package.yml`. Cache settings, runner count, hosted or paid runners. Dropping any test or platform. The speed page (SP-47 writes these numbers into it).

## Stop and report when
Standard. Also stop when the pinned nextest rejects the chosen partition kind.
