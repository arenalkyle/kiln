# 038: A covered sub-Ticket can be switched off
**Status:** decided
**Decision:** Switching a covered sub-Ticket off keeps Ghosts away from it and everything below it, until you switch it on again. The exception is kept per Ticket in local app data (`ghost_off`, docs/FORMATS.md). A step already running there finishes and is recorded, as when a directly allowed Ticket is switched off.
**Why:** Before, the switch did nothing and still showed on. Decided by: the owner.
**Rejected:** An exception stored in the parent's yes, which a new yes on the parent would drop.
**Affects:** SPEC.md R-G6; SP-34; ticket/agent_ready.rs, ticket_prefs.rs, app/src/sidebar.rs.
