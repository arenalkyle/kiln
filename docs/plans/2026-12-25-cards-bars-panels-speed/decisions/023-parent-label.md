# 023: Allowing a parent Ticket allows its whole tree
**Status:** decided
**Decision:** The owner's agent-ready on a parent Ticket covers every Ticket below it, also those added later, by the owner or by an agent working in that tree. A Ticket outside the tree still needs the owner's own yes. Moving a Ticket into an allowed tree by an agent asks first. Taking the label off stops the tree from starting anything new.
**Why:** Owner, round 5: 1a, "i think sub-tickets within the same plan that are added can be done by the sub-agents. doenst need my approval."
**Rejected:** Asking for each Ticket an agent adds; allowing each sub-Ticket by hand.
**Affects:** SPEC.md R-G6; ADR-0021 and docs/phases/58-ghost-director.md; core/src/ghost/queue.rs.
