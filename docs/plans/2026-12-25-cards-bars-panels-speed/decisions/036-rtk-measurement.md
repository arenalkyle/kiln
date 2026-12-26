# 036: How rtk is measured
**Status:** decided
**Decision:** Without new model runs. The same recorded commands from this repository run once raw, once through `rtk` and once through Kiln's trimming; size is counted in characters divided by four. Refused, failed and repeated calls and the time are counted from existing transcripts, as totals only. Nothing from a transcript goes into the repository but numbers. The result goes to the owner as a recommendation; no setting is changed.
**Why:** It costs no tokens, repeats exactly and exposes nothing personal. Decided by: delegated to the planner (owner, 2026-12-25: "you decide the questions for the rest. UX in mind.").
**Rejected:** An A/B test with agents, which costs money and varies more than the effect.
**Affects:** SPEC.md R-V1; docs/speed-tracking.html.
