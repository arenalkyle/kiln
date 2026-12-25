# What agents reported, and what became of it

| Times | Issue | State |
|---|---|---|
| 6 | `docs/ARCHITECTURE.md` has no entry for panel widths, the start box, the Session bar, the Ghosts button or result cards | open: add with the sub-plans that touch them |
| 3 | `app.rs` is very long, and the top bar is written inline in it | open: the top bar moves to its own module (R-B1) |
| 3 | "Session card", "result card" and "phase" are used for different things | open: glossary entries (ADR-0027) |
| 3 | Findings failed the plan check only at the end | fixed: the skills repository, pull request 4 |
| 3 | A hook that rewrites commands made auto mode refuse calls | open: measured in R-V1 |
| 2 | Account names are made in four files with two rules | open: one function (R-S3) |
| 1 | `gate.ts` does not start on Node 22.14 without an option | closed: a lean plan uses no gate script |
| 2 | Several commands in one Bash call get no verdict from the auto mode check after a hook rewrites them | open: measured in SP-17 |
| 2 | Command output is cut without a way to page inside the call | open: SP-17 compares the trimming |
