# STATUS

_Last updated: 2026-12-25_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · CI: [docs/CI.md](docs/CI.md) · Speed: [docs/CI-SPEED.md](docs/CI-SPEED.md), [speed page](docs/speed-tracking.html) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

Current run (not merged): cards, bars, panels, Ghosts and speed; 47 of 47 sub-plans landed (run head c026d3a plus status commits), not pushed yet. Draft PR #20 is red until the next push. State and next steps: [plan status](docs/plans/2026-12-25-cards-bars-panels-speed/STATUS.md).

Speed targets still open: CI wall median under 240 s (no green run on a ready PR yet to count); tokens per sub-phase 1.44 M weighted against a 0.91 M target. macOS screenshot baselines are re-recorded; CI first checks them when #20 leaves draft.

## Done (on `main`)

- Phases 1 to 42 and 44 to 64, all sub-phases: PR #16 (squash `f70b977`), includes phone notifications (64.2).
- CI speed: PR #17 (`8fe95bd`) and PR #18 (`8b0b238`). Windows runners keep `target/`; macOS tests in three shards; macOS tests run only on ready PRs.
- CI wall time about 5.7 min, against 8.4 before the speed work and a 6.2 min original median. The 50% goal is not met.

Not tried by hand: phone notifications (64.2), graph view, most screens.

## Next

1. CI speed, from [CI-SPEED.md](docs/CI-SPEED.md): keep the test job green; keep other load off the Windows runners; shorten the slowest e2e tests and fix flaky ones; agent loop; move gpui-free modules out of `app` (ADR-0026).
2. Open minors (handoff queue): 60.2 grown-box layout and tests; 64.2 push sends one at a time and drops non-404/410 errors silently; flaky notify e2e timeouts and wall-clock layout timing test; `spike/target` is uncapped.
3. README pictures; package workflow.

## Dropped

- Phase 43 (WSL Sessions), by the user on 2026-12-25.

## User to do

- Manual checks in [MANUAL-CHECKS.md](MANUAL-CHECKS.md) (cards, bars, panels and Ghosts looks; trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings, sounds, notifications, phone push).
