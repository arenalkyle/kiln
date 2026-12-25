# 034: What the usage panel counts
**Status:** decided
**Decision:** A repository is the main checkout of a Session's folder, so worktrees count for it. It is shown by folder name, with the parent folder when two are alike. Repositories and Tickets have the same four columns: tokens and cost today, tokens and cost in 7 days, with a rule between the two days. Rows are sorted by 7-day cost. Cost is at list prices, marked "about", with the date in the tooltip. The model sections, the limits and Changes stay. A deleted Ticket shows its ID and "deleted". An account removed from Settings disappears with its figures (row 38). Usage from other Workspaces, whose folders this one does not know, is one row "Other Workspaces". "Today" starts at midnight UTC, as now.
**Why:** The owner wants to see where usage goes; the same columns make both groups comparable. Decided by: delegated to the planner (owner, 2026-12-25: "you decide the questions for the rest. UX in mind.").
**Rejected:** A tab per group; plan-wide percentages per repository.
**Affects:** SPEC.md R-U1, R-U2; usage.rs, usage_panel.rs.
