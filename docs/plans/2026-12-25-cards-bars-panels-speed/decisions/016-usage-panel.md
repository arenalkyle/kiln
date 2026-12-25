# 016: The usage panel shows repositories and parent Tickets
**Status:** decided
**Decision:** The "Session N" rows go. In their place are two groups: repositories, with tokens and cost today and in the last 7 days, and parent Tickets of the last 7 days. A parent Ticket is listed when it or any Ticket below it was worked on in the last 7 days, and its figures include the Tickets below it. Columns are visibly separated.
**Why:** Owner, round 2: "i think repos is fine, not plans? I think parent tickets for last 7 days can also be included in this."
**Rejected:** Per model; limits and totals only.
**Affects:** SPEC.md R-U1, R-U2; `crates/app/src/usage_panel.rs`.
