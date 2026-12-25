# 037: A run that changed `.claude` settings goes on without loading them
**Status:** open (non-blocking, default: later steps of that run load the user source only)
**Decision:** Normally a Ghost step loads user, project and local settings (001). When the run itself has changed a hook or a `.claude` settings file, the run goes on and its result card says so (006), but its later steps load the user source only. A link or an unreadable file in `.claude` still refuses the step, as today.
**Why:** Without this, a Ghost could write its own permission rules and load them in its next step. ADR-0028 keeps auto mode and never skips permissions, and the limit the owner accepted covers scripts that hooks run, not permission rules. Both accepted lines cannot hold in this one case, so the safer one is the default and the owner may choose otherwise.
**Rejected:** Loading the changed files in the same run; stopping the run, which 006 rules out.
**Affects:** SPEC.md R-G1, R-G2; SP-33.
