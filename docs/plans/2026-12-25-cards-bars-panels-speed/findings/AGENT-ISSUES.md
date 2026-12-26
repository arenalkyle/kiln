# What agents reported, and what became of it

| Times | Issue | State |
|---|---|---|
| 10 | A build or check runs past the foreground limit of about 3 minutes and moves to the background | not fixed: the limit is Claude Code's; agents wait with one short command on the check's lock |
| 7 | A full check waited for a free slot on the Linux build machine | fixed: the check script runs up to four at once |
| 6 | `docs/ARCHITECTURE.md` has no entry for panel widths, the start box, the Session bar, the Ghosts button or result cards | fixed: the entries are in its panels section |
| 5 | A hook that rewrites commands made auto mode refuse calls | fixed: the rewrite hook is removed and `rtk` is typed, which a check enforces (R-V1) |
| 5 | Command output is cut without a way to page inside the call | not fixed: `rtk` keeps its cuts; `rtk proxy` gives the whole output, and Kiln's own trimming limit is unchanged |
| 5 | Builds were slow in a new worktree and long on the owner's PC | fixed: Linux checks run on a separate build machine |
| 5 | Some tests fail only under load | not fixed: each passes alone, none is retried, and the causes are not traced because this sub-plan changes no code; follow-up: one unit on the slow and load-only tests after pull request 20 |
| 4 | Screenshot baselines were re-recorded by hand | fixed: a script re-records only the images that differ; there is still no tool to crop them |
| 3 | `app.rs` is very long, and the top bar is written inline in it | fixed: the top bar is in `crates/app/src/top_bar.rs`; `app.rs` is still long |
| 3 | "Session card", "result card" and "phase" are used for different things | fixed: `GLOSSARY.md` defines Phase, Sub-phase, Session card and Result card (ADR-0027) |
| 3 | Findings failed the plan check only at the end | fixed: the skills repository, pull request 4 |
| 3 | A sub-plan's file list missed a file that had to change | fixed: callers of every changed signature are searched before a build and added to the brief |
| 3 | `rtk grep` with alternation or several paths errors, cuts its output or hangs | not fixed: that is `rtk`'s behaviour; agents use the Grep tool |
| 2 | Account names are made in four files with two rules | fixed: one function, `account_names` in `crates/core/src/accounts.rs` (R-S3) |
| 2 | Several commands in one Bash call get no verdict from the auto mode check after a hook rewrites them | fixed: the rewrite hook is removed (SP-17) |
| 2 | Each agent rebuilt the low-priority cargo wrapper | fixed: the brief gives the one command to type |
| 2 | `rtk` warns "No hook installed" on every call | not fixed: the warning is `rtk`'s; its setup command would bring the rewrite hook back |
| 2 | The test helper for opening a Settings section was test-only, and Settings shows one section at a time | fixed: `open_section_of` can be used (SP-26) |
| 1 | `gate.ts` does not start on Node 22.14 without an option | closed: a lean plan uses no gate script |
| 1 | The remote check prints only test names, not why a test failed | not fixed: the full log stays on the build machine |
| 1 | Phone browser tests never run on the build machine, which has no Chrome | not fixed: nothing is installed there |
| 1 | A screenshot baseline was already stale where a sub-plan branched | not fixed: seen once |
| 1 | A caller's own time limit cut a queued check | fixed: the brief forbids wrapping the check in `timeout` |
| 1 | The agent kit's default model and the settings default could differ | not fixed: seen once |
| 1 | Card text tests drag by pixel position | not fixed: seen once |
| 1 | No tool shows the sidebar for a Ticket that is covered | not fixed: seen once |
| 1 | It was unclear which Python can run a workflow step on the owner's PC | not fixed: seen once |
