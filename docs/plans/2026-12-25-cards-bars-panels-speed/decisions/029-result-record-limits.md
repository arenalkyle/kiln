# 029: Limits and place of a result and its pictures
**Status:** decided
**Decision:** The record's fields and limits are the block `ResultDraft` in PLAN.md. Only the headline is required. Unknown keys, unknown Ticket IDs and broken limits are refused together, with exit code 2, and nothing is written. Pictures are PNG or JPEG, 5 MB each, at most 12 files and 20 MB per card, from the places `kiln decide` allows. They are copied to `<Workspace>/.kiln/cards/<card id>/`, as ADR-0027 says. The card record itself stays in `cards.jsonl`.
**Why:** The limits keep a card readable at 460 px and follow `kiln decide`, which agents know. Decided by: delegated to the planner (owner, 2026-12-25: "you decide the questions for the rest. UX in mind.").
**Rejected:** Pictures in local app data, which ADR-0027 excludes; no limits.
**Affects:** SPEC.md R-C1, R-C10; docs/FORMATS.md.
