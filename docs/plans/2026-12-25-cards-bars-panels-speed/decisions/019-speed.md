# 019: Speed target and what is left out
**Status:** decided
**Decision:** CI wall time of a ready pull request at 4 minutes or less (median of ten green runs) and half the tokens per sub-phase (0.91 M weighted, from 1.82 M). No test or platform is dropped; anything that would needs the owner first. The app split (ADR-0026) is not done now. First: even out the three macOS test jobs, then the levers of findings/05-minors-speed.md that keep coverage, then what agents report. Each gain is measured before and after and written into speed-tracking.html.
**Why:** Owner, rounds 2 and 5: 5a, "find more parts for the speed work always in this project!"; 4a. Latest run: 326 s, macOS test jobs 163, 195 and 299 s.
**Rejected:** 3 minutes, which needs paid runners or fewer macOS tests; no target; the app split, 6% of the app and no CI gain.
**Affects:** SPEC.md R-V1 to R-V4; .github/, docs/CI-SPEED.md, speed-tracking.html. ADR-0026 stays proposed, with a line that it was put off.
