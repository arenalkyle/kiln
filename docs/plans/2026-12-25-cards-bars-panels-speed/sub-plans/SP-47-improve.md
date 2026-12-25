---
id: SP-47
title: Repeated issues fixed, speed page, status
kind: docs
repo: kiln
model: sonnet
depends_on: [SP-01, SP-08, SP-12, SP-14, SP-15, SP-16, SP-17, SP-22, SP-26, SP-29, SP-30, SP-32, SP-35, SP-36, SP-45, SP-46]
base_sha:
status: todo
---
## Goal

The owner sees what agents tripped over and what was done, where the speed targets stand, and what is left for them to check by hand.

## Read first

Read only these.

- SPEC.md R-A2, R-V2, R-V3, R-V4, R-M2; decisions 018, 019, 020, 023, 024, 025; each requirement marked `owner check` (R-G1, R-C7, R-S2, R-C8, R-C9, R-C12, R-G5, R-B3, R-B5, R-B7).
- `findings/AGENT-ISSUES.md`, every `findings/SP-*-notes.md`, `findings/SP-17-rtk.md`, the Issues block of every report, and rows 8, 16, 20, 21, 22 of `findings/06x-to-run-1.md`.
- `docs/speed-tracking.html` (data block and its rules comment), `MANUAL-CHECKS.md` (last two sections, for the form), `STATUS.md`, the Artifact line in `CLAUDE.md`.
- `docs/USER_GUIDE.md`, by heading: "Title bar", "Sessions and terminals", "Cards, diffs, review", "Session cards", "Catch up", "Ghosts".

## Files

- Modify: `findings/AGENT-ISSUES.md` (plan folder), `docs/speed-tracking.html`, `MANUAL-CHECKS.md`, `STATUS.md`, `docs/USER_GUIDE.md`
- Modify: whatever a fix for a repeated issue needs (at most 5 files; a script goes in `.github/scripts/`)

## Interfaces

- Consumes: SP-01's `issues` entries `{"times", "issue", "done", "gain"}`; SP-15's notes (run ids, seconds, test counts); SP-17's figures.
- Produces: nothing later.

## Tests

- `every_repeated_issue_has_an_outcome` (R-A2): in `AGENT-ISSUES.md`, each row with Times 2 or more has a State starting `fixed:` or `not fixed:` with a reason; `grep -c "| open" findings/AGENT-ISSUES.md`, then `0` for those rows.
- `the_page_lists_each_repeat` (R-A2): `issues.length` in the data block equals the number of rows with Times 2 or more.
- `the_page_states_both_medians` (R-V2, R-V3): the data block holds the CI wall median with n and the run ids, and the token median with n; `JSON.parse` of the block exits 0.
- `a_missed_target_is_explained` (R-V4): for a median over 240 s or over 0.91 M, `reach` names the levers tried, each measured gain and what is left.
- `the_owner_list_is_complete` (R-M2): the new section of `MANUAL-CHECKS.md` names all ten `owner check` requirements and the rows left to the owner.

## Steps

- [ ] Add every report's Issues lines to `AGENT-ISSUES.md`, merging the same issue and raising its count.
- [ ] For each row with Times 2 or more: fix it (script, map entry in `docs/ARCHITECTURE.md`, code) or write why not. A change to the owner's Claude settings or global skills is not made: raise it with `kiln decide`, and the row reads `not fixed: proposed on a card`.
- [ ] CI median (R-V2): the last ten green `ci` runs on a ready pull request after SP-15, wall = run start to the last job's end (`gh run view <id> --json jobs`). With fewer than ten, state n and leave the target open. Keep the run ids.
- [ ] Token median (R-V3): copy `speed/token_measure.py` from the main checkout's worktree `handoff-44-64` to the scratch folder, change its sub-phase pattern (today `[4-6]\d\.[12]`) to `SP-\d\d`, run it with `python -I` on this run's sessions, and take `median sub-phase weighted` and n. Only totals go into the repository.
- [ ] Write the `issues` list, both medians, `updated` and `reach` into the page; add SP-17's area from its notes if it is missing.
- [ ] Rows: 8 and 16 go to `MANUAL-CHECKS.md` (16: push on a real phone, under "64.2 Notifications" if already there); 20 is closed when the artifact step succeeds; 21 is closed as the owner's list itself; 22 is closed as decided (023, 024, 025); 33 (from SP-02) goes on the owner's list. Add a `## Cards, bars, panels, Ghosts and speed` section with a box per `owner check`, each saying what to do and what to see.
- [ ] `docs/USER_GUIDE.md`: correct only the headings above where they describe what changed (Catch up is gone; bars, panels, start box, result cards, Ghosts, usage panel).
- [ ] Overwrite `STATUS.md` with the current state and date.
- [ ] Refresh the overview artifact as `CLAUDE.md` says, republishing to the same one, with no plan or progress in it. When it cannot be reached, say so in the report; row 20 then stays on the owner's list.
- [ ] Point Ticket kiln-1 at the page: `kiln comment kiln-1 "The speed page is now docs/speed-tracking.html in the repository."` with `--workspace` the main checkout. The command cannot edit the Ticket's body; say so in the report.
- [ ] Last: the five checks pass.

## Gate
The checks under Tests; if a fix changed code, the PLAN.md gates for its crate.

## Report
Standard.

## Out of scope

New speed levers that need the owner (levers 7, 8, 14, 22). Publishing anything new. Merging the pull request. Changing SPEC.md, PLAN.md or decisions.

## Stop and report when
Standard.
