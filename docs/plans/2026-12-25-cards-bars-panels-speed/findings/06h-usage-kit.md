# Minors, batch H: usage-kit

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: core/src/usage.rs, usage/limits.rs, savings.rs, proposals.rs, kit.rs, app/src/usage_panel.rs, docs. Clash: usage_panel.rs (38; may be moot as per-Session rows go, the account sections stay).

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 38 | 52.2 removed account keeps showing figures | open (the doc comment says it is meant) | app/src/usage_panel.rs:66-71, core/src/usage/limits.rs:323-330 | small | S | usage_panel.rs, usage/limits.rs |
| 40 | 52.2 prune drops a learned account, log reread every poll | open | core/src/usage.rs:651-655 | small | S | core/src/usage.rs |
| 41 | 56.2 Kit version 0.0.0 gives no mark | open | `Cargo.toml:7` (repo root), core/src/kit.rs:256 | small | S | kit.rs, savings.rs |
| 42 | 56.2 first change after upgrade gives no mark | open (documented: the first call only remembers) | core/src/savings.rs:176-187 | small | S | savings.rs |
| 43 | 56.2 report counts only this computer's Sessions | open (read) | core/src/savings.rs:471-540 | small | M | savings.rs |
| 44 | 56.2 recost skews when usage exceeds the retro (list price replaces recorded cost) | open | core/src/savings.rs:385-409 | serious | M | savings.rs |
| 45 | 56.2 removing a merged Ghost worktree drops its Tickets from the report | open (read; a missing folder gives no project; `docs/CLI.md (400)` says it is left out) | core/src/proposals.rs:199-206 | small | M | savings.rs, proposals.rs |
| 46 | 56.2 script-card mark missing from FORMATS and CLI docs | not checkable (`docs/CLI.md (398)` names the proposal mark; FORMATS "Savings marks" not read) | `docs/CLI.md (398)`, `docs/FORMATS.md (632-649)` | small | S | docs |
