---
id: SP-01
title: Planning rules, Issues block, glossary, speed page in docs/
kind: docs
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal

Every later agent reads the planning, reporting and token rules in the repository, and the speed page lives at `docs/speed-tracking.html`.

## Read first

Read only these sections.

- SPEC.md R-A1 and R-A3; decisions 020 and 021 in the plan folder.
- `findings/05-minors-speed.md` levers 13, 15 to 18, 20 and 21.
- `CLAUDE.md` L56-78, `docs/phases/README.md` L72-90.
- `GLOSSARY.md` L1-60 (the `## Work` entry pattern: bold term, one or two sentences, `_Avoid_`).
- `docs/adr/0027-result-cards.md`, `docs/adr/0028-ghosts-like-sessions.md`, and the Consequences or Status part of ADRs 0019, 0021 and 0026.
- `docs/ARCHITECTURE.md` L54-97 (pattern for a "Where to hook in" subsection).
- `speed-tracking.html` in the main checkout's worktree kept for the Phases 44 to 64 handoff (the main checkout is the parent of `git rev-parse --git-common-dir`). It is one page: a JSON block `<script type="application/json" id="data">` with `updated`, `basis`, `reach`, `areas`, `improvements`, then a script that draws the tables.

## Files

- Create: `docs/speed-tracking.html`
- Modify: `CLAUDE.md`, `docs/phases/README.md`, `GLOSSARY.md`, `docs/ARCHITECTURE.md`, `docs/adr/0019-claude-accounts.md`, `docs/adr/0021-ghost-sessions.md`, `docs/adr/0026-app-model-crate.md`

## Interfaces

- Consumes: nothing.
- Produces, for SP-17 and SP-47: `docs/speed-tracking.html` with a top-level key `"issues": []` in the data block. An entry is `{"times": number, "issue": string, "done": string, "gain": string}`. The script draws it before the areas as a table headed `Issues reported by agents` with the columns Times, Issue, What was done, Gain; an empty list shows one line, `None yet`. The rules comment above the data block describes the entry.

## Tests

- `claude_md_does_not_grow` (R-A3): `wc -c < CLAUDE.md`, then 7920 or less.
- `claude_md_has_the_planning_section` (R-A3): `grep -c "^## Planning" CLAUDE.md`, then `1`.
- `both_briefs_ask_for_the_issues_block` (R-A1): `grep -l "Issues block" CLAUDE.md docs/phases/README.md`, then both paths.
- `the_glossary_names_cards_and_phases` (R-A1): `grep -c -E "^\*\*(Result card|Session card|Phase|Sub-phase)\*\*" GLOSSARY.md`, then `4`.
- `the_speed_page_holds_nothing_personal` (R-A2): case-insensitive grep of the page for `Users[\\/]`, `[A-Z]:\\`, `/home/`, an e-mail pattern, `$USERNAME`, `$COMPUTERNAME` and `git config user.name`, then no line.
- `the_speed_page_data_parses` (R-A2): extract the data block and run `JSON.parse` on it with node, then exit 0, `issues.length` 0.
- `the_map_names_what_exists` (R-A1): `grep -c -E "columns|StartBox|SessionBar|toggle-ghosts" docs/ARCHITECTURE.md`, then 4 or more.

## Steps

- [ ] Add `## Planning` to `CLAUDE.md`: plans in `docs/plans/`, decisions in the plan folder, ADRs in `docs/adr/` with the next free number; one worktree and one local commit per sub-plan, merged into one run branch; one draft pull request to main per plan, which only the owner merges; Sonnet builds and reviews, Haiku does small contained work, the session model plans; every brief asks for the Issues block (blocked or slowed, CI and build ideas, hard to find, rebuilt by hand), a report without it is sent back, and what is reported twice becomes work in the same plan; token rules are under "Agent loop" in `docs/phases/README.md`.
- [ ] In `docs/phases/README.md` add the Issues block rule under "Rules for all of them", and under "Agent loop" one short line each: batch independent tool calls in one turn; keep the main context small and start a fresh session per wave; one final report per agent, no progress messages; a reviewer starts from `git diff --stat`; a wait over 4 minutes runs targeted checks only. The 150 s background rule is already there.
- [ ] Pay for the additions in `CLAUDE.md`: move steps 1, 2, 3 and 6 of `continue plan` and the "Checks by role" bullet into `docs/phases/README.md` (new `## Running continue plan`, and "Agent loop"), leaving one pointer line each; delete the bullet "Expect GPUI API churn on version bumps" (the Platform section already says it). Keep "Never push `main`", the CI and pull request step, the review step and "Stop and ask" in `CLAUDE.md`. Check: `claude_md_does_not_grow` passes.
- [ ] Glossary: add **Result card** (ADR-0027: a card for finished work with structured content and Kiln's facts) under Attention; **Phase** (a parent Ticket) and **Sub-phase** (a child Ticket of a Phase) under Work. Keep the **Session card** entry and add "result card" to its `_Avoid_` list.
- [ ] ADR-0019, under Consequences: Kiln reads three fields of `.claude.json` (display name, full name, email) to name an account, and no credential. ADR-0021: a known limit of hooks under Ghosts, see ADR-0028. ADR-0026, under Status: put off on 2026-12-25, about 6% of the app and no CI gain; still proposed.
- [ ] `docs/ARCHITECTURE.md`, under "Where to hook in", for today's code: panel widths (`AppView::columns` in `app/src/app.rs`, `arrange` in `app/src/panel_sides.rs`, `panel_order` in `core/src/ui_state.rs`); start box (`StartBox`, `app/src/start_box.rs`, its events handled by `SessionBar`); Session bar (`SessionBar`, `app/src/session_bar.rs`); Ghosts button (id `toggle-ghosts` in `app/src/app.rs`, `set_ghosts_open`).
- [ ] Copy the speed page to `docs/speed-tracking.html`, run the personal-data check and reword or remove what it finds, then add the `issues` list. Leave the original in place.
- [ ] Last: the seven checks pass.

## Gate
The seven checks under Tests. No cargo run: no code changes.

## Report
Standard.

## Out of scope

Numbers on the page (SP-17, SP-47). Result card code and docs of their format. `STATUS.md`. The owner's agent files and settings.

## Stop and report when
Standard.
