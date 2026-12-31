# STATUS

_Last updated: 2026-12-31_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · CI: [docs/CI.md](docs/CI.md) · Speed: [docs/CI-SPEED.md](docs/CI-SPEED.md), [speed page](docs/speed-tracking.html) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

Last run: the app split (pull requests #23 to #49 and its closing one, [plan status](docs/plans/2026-12-26-app-split/STATUS.md)). Deferred by the owner: the Claude settings check and the other small items.

Speed targets still open: CI wall median under 240 s (383 s, n 1 of 10); tokens per sub-phase 1.44 M weighted against a 0.91 M target.

## Done (on `main`)

- App split, 31 of 31 phases: pull requests #23 to #50. SP-29 (higher local limit, left at 4) closed by the owner. Counts: [CI-SPEED.md](docs/CI-SPEED.md#counts-of-the-app-split-run-m).
- CI on `main` skips the Linux and Windows jobs for a tree already tested in its pull request ([CI.md](docs/CI.md)).
- Cards, bars, panels, Ghosts and speed, 47 of 47 sub-plans: PR #20 (`73fc82f`); CI on `main` passed.
- Phases 1 to 42 and 44 to 64, all sub-phases: PR #16 (squash `f70b977`), includes phone notifications (64.2).
- CI speed: PR #17 (`8fe95bd`) and PR #18 (`8b0b238`). Windows runners keep `target/`; macOS tests in three shards; macOS tests run only on ready PRs.
- CI wall time about 5.7 min, against 8.4 before the speed work and a 6.2 min original median. The 50% goal is not met.

Not tried by hand: phone notifications (64.2), graph view, most screens.

## In progress

- Nothing.

## Next

1. CI speed, from [CI-SPEED.md](docs/CI-SPEED.md): keep the test job green; keep other load off the Windows runners; shorten the slowest e2e tests and fix flaky ones; agent loop.
2. Open minors (handoff queue): 60.2 grown-box layout and tests; 64.2 push sends one at a time and drops non-404/410 errors silently; flaky notify e2e timeouts; `spike/target` is uncapped; app split [minor findings](docs/plans/2026-12-26-app-split/STATUS.md#minor-findings).
3. README pictures. Windows signing: built, applied to SignPath on 2026-12-31, waiting for its answer; v0.0.0 is released unsigned ([SIGNING.md](docs/SIGNING.md)); no signed run or Mac `dev.sh` run tried yet.

## Dropped

- Phase 43 (WSL Sessions), by the user on 2026-12-25.

## User to do

- Manual checks in [MANUAL-CHECKS.md](MANUAL-CHECKS.md) (cards, bars, panels and Ghosts looks; trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings, sounds, notifications, phone push).
