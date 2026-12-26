# 031: A stored review model is never changed
**Status:** decided
**Decision:** The default of `models.review` becomes haiku. Kiln writes a model to settings.toml only when it differs from the default, so nobody has a stored `sonnet` for the review. Everyone without another choice moves to haiku; any other stored model is kept, as decision 011 says. The panel shows the value at the top right, so one click changes it.
**Why:** An old choice of sonnet cannot be told from the default, and haiku is what the owner asked for. Decided by: delegated to the planner (owner, 2026-12-25: "you decide the questions for the rest. UX in mind.").
**Rejected:** Asking once after the update.
**Affects:** SPEC.md R-G3; settings.rs, ghosts_panel.rs.
