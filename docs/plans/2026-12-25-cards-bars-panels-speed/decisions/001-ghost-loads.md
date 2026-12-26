# 001: A Ghost loads what a normal Session loads
**Status:** decided
**Decision:** A Ghost loads the user setting source too: personal hooks, skills, plugins, agents and CLAUDE.md, beside Kiln's own hooks. There is no switch for it. Permissions stay as they are: auto mode, never skipped.
**Why:** Owner, round 1: 1a; round 5: "kiln, me, and Ghost work as one... Ghost loads my setup." The first request grows from 14,449 to 22,461 tokens (docs/phases/57-ghost-runs.md).
**Rejected:** Skills without hooks. A switch that leaves only the hooks out: Claude Code has no documented way (disableAllHooks stops Kiln's hooks too). A switch back to the small start: not picked by the owner in round 5, read from the answer to question 3.
**Affects:** SPEC.md R-G1; notes on ADR-0021 and Phase 57.2; answers card 01a2a8e84335c574b0b5.
