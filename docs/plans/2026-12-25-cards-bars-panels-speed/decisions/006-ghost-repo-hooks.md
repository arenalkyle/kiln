# 006: Ghosts run in repositories with committed Claude hooks
**Status:** decided
**Decision:** The refusal is removed: a Ghost runs in every repository, and its committed hooks run as in a normal Session. When a Ghost's own work changes a hook or a `.claude` settings file, its result card says so; the run is not stopped.
**Why:** Owner, round 2: "why wouldnt a Ghost run in repos with Cluade hooks? they're just sub-agents / agents that are doing work."
**Rejected:** A switch per repository; keeping the refusal. Known limit, to record in ADR-0021: a hook runs outside auto mode's checks, so a Ghost could edit a script that a hook then runs.
**Affects:** SPEC.md R-G2; `committed_hooks` in `crates/core/src/ghost/mod.rs`; docs/phases/58-ghost-director.md; answers card 01a2a919dcb5ec012d98.
