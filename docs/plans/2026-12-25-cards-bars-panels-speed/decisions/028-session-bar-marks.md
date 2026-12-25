# 028: A status mark in the Session bar has its own place
**Status:** decided
**Decision:** An entry has three fixed places from left to right: the kind icon (18 px), the number (18 px) and the status mark (14 px), with 2 px between them, centred in the 60 px row. The mark (hand, triangle, clock, dot) no longer hangs over the icon. Its place stays free when there is no mark, so nothing moves when one appears. A tab without a number uses the same places. The bar stays 68 px wide.
**Why:** The owner's first complaint, "icons like a clock are smushed and collide with the number", had no requirement; this adds R-B7. The mark hangs 8 px over a 4 px gap today. Decided by: delegated to the planner (owner, 2026-12-25: "you decide the questions for the rest. UX in mind.").
**Rejected:** A wider bar; a mark over the icon's other corner, where the coloured edge is.
**Affects:** SPEC.md R-B7; session_bar.rs.
