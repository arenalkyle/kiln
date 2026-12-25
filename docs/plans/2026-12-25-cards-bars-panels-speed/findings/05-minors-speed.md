# 05 speed levers, not done

Part A (open minors) is removed: it is outdated, and `findings/06-minors.md` replaces it. Numbers and done work: `findings/05a-speed-status.md`.

## Unverified

Every lever is an estimate from the notes.

Lever 1, Windows: no build jobs beside the test run. Saves up to about 1.5 min of the Windows test job; no coverage lost; a workflow change only.

Lever 2, Windows: CARGO_BUILD_JOBS from 4 to 8 for cold builds. Saves 60 to 120 s cold, little warm; conflicts with lever 1.

Lever 3, smoke built from the same target as the tests. Saves about 200 s of Windows runner time; wall time only if critical; no coverage lost if the smoke still runs.

Lever 4, injectable long timers (CONFIRM_WITHIN, IDLE_CHECK_EVERY, POLL_EVERY, sleep 6). Saves 30 to 60 s of test time and 10 to 20 s of smoke wall; keep one test with the real values.

Lever 5, dev profile opt-level 1 for dependencies. Saves 10 to 40 percent; speculative; local only.

Lever 6, shorten slow e2e tests and fix flaky ones. Saves 0.3 to 0.7 of the macOS and Windows test runs; days of work.

Lever 7, Linux-only check on pushes to `ci/**`. Saves about 1.7 to 7 min per push; drops macOS and Windows coverage on those pushes; the owner must accept the trade.

Lever 8, Windows lint and test on hosted runners. Less self-hosted load; not measured; needs runner cost and cache decisions from the owner.

Lever 9, move gpui-free modules out of `app` (ADR-0026, proposed). Saves 10 to 30 s on those edits; 1 to 2 days; the owner must accept the ADR.

Lever 10, break the 37-module cycle in `app`, then split the gpui side. Maybe 30 to 50 percent of app incremental; a guess; days.

Lever 11, merge the 25 `core` integration test binaries per crate. Unmeasured; keeps the tests if merged.

Lever 12, shard macOS more than three ways. Gains little; not proposed.

Lever 13, batch independent tool calls in agent files. About 7 percent of tokens; estimate.

Lever 14, lower effort for fix, re-review and merge. About 5 percent; quality risk; needs an A/B test and the owner.

Lever 15, smaller main context and a fresh session per wave. 6 to 8 percent; estimate.

Lever 16, one final report per agent, no progress messages. About 3 percent.

Lever 17, reviewer starts from `git diff --stat`. 4 to 5 percent.

Lever 18, waits over 4 min run targeted checks only, keeping the prompt cache. Up to 3 percent.

Lever 19, one merge script. 2 to 3 percent; the owner must accept it.

Lever 20, trim the startup CLAUDE.md. 1 to 2 percent.

Lever 21, run anything over 150 s in the background from the start. 620 calls were cut at 180 s, per the notes.

Lever 22, stop the RTK hook and auto-mode clash. About 40 agent-minutes per 3 h, a guess; needs the owner's settings.

Lever 23, one shared `CARGO_TARGET_DIR`. Rejected in the notes: lock waits.
