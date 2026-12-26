# Phases 44 to 64

_Specified 2026-12-23 from a grilling session with the user. Not started. The user starts it with `continue plan`._

One file per phase, so that a builder loads this page and its own phase only. Phases 1 to 43 are in [PHASES.md](../PHASES.md).

**Goal:** a calmer window, several Claude accounts, work that runs without a terminal and lands as pull requests, and less spent on tokens.

| Phase | What | Sub-phases |
| --- | --- | --- |
| [44](44-groundwork.md) | Groundwork: split the shared files | 44.1 terminal area, 44.2 settings and cards |
| [45](45-bars.md) | Status bar and Session bar fixes | 45.1 status bar, 45.2 narrow Session bar |
| [46](46-keys.md) | Text input and keys | 46.1 dictation and line keys, 46.2 Ctrl+number |
| [47](47-prompt.md) | Claude's prompt | 47.1 pinned while scrolling, 47.2 Ctrl+click |
| [48](48-settings-page.md) | Settings page | 48.1 sections, search, footer, 48.2 previews |
| [49](49-settings-new.md) | New settings | 49.1 look, shell, status bar, hidden keys, 49.2 shortcuts |
| [50](50-panels.md) | Panel sides | 50.1 side panels, 50.2 Session bar |
| [51](51-accounts.md) | Claude accounts | 51.1 core, 51.2 Settings page |
| [52](52-start-box.md) | Starting Sessions, usage by account | 52.1 start box, 52.2 usage |
| [53](53-pr-cards.md) | Card labels and PR cards | 53.1 core, 53.2 the look |
| [54](54-improvement-cards.md) | Skill, hook and script cards, mock-ups | 54.1 core, 54.2 in the app |
| [55](55-context.md) | Smaller contexts | 55.1 trim output, 55.2 Continue fresh |
| [56](56-models.md) | Model per job, proof of savings | 56.1 agents and skill Kiln brings, 56.2 comparison |
| [57](57-ghost-runs.md) | Ghosts: one run | 57.1 repository, label, worktree, 57.2 the run |
| [58](58-ghost-director.md) | Ghosts: the director | 58.1 queue and stages, 58.2 pull requests |
| [59](59-ghost-app.md) | Ghosts in the app | 59.1 sidebar, 59.2 settings and take over |
| [60](60-graph.md) | Ticket graph | 60.1 tree, 60.2 full graph |
| [61](61-retro-facts.md) | Retro: facts and score | 61.1 facts, 61.2 Haiku |
| [62](62-retro-findings.md) | Retro: repeated findings | 62.1 counting, 62.2 in the app |
| [63](63-phone-server.md) | Phone: server | 63.1 server and pairing, 63.2 actions |
| [64](64-phone-app.md) | Phone: app | 64.1 page, 64.2 notifications |

ADRs: [0019](../adr/0019-claude-accounts.md) accounts, [0020](../adr/0020-ticket-repository.md) a Ticket's repository, [0021](../adr/0021-ghost-sessions.md) Ghosts, [0022](../adr/0022-saving-skills-and-hooks.md) saving skills and hooks, [0023](../adr/0023-phone-access.md) phone, [0024](../adr/0024-retro-records.md) retro records.

## What runs in parallel

Sub-phases of one step share no source file. A step starts when what each of its sub-phases needs is merged into the run branch, so a sub-phase whose needs are met may start before the rest of the earlier step is done, if no running sub-phase has one of its files.

| Step | In parallel | Count |
| --- | --- | --- |
| 1 | 44.1, 44.2 | 2 |
| 2 | 45.1, 45.2, 46.1, 48.1, 51.1, 53.1, 57.1, 61.1 | 8 |
| 3 | 46.2, 47.1, 48.2, 50.1, 53.2, 54.1, 55.1, 57.2, 61.2 | 9 |
| 4 | 47.2, 49.2, 51.2, 52.1, 54.2, 56.1, 58.1 | 7 |
| 5 | 49.1, 50.2, 58.2, 62.1, 63.1 | 5 |
| 6 | 52.2, 59.1, 62.2, 63.2 | 4 |
| 7 | 55.2, 56.2, 60.1, 64.1 | 4 |
| 8 | 59.2, 60.2, 64.2 | 3 |

What each needs, besides step 1:

| Sub-phase | Needs | Sub-phase | Needs |
| --- | --- | --- | --- |
| 46.2 | 45.2 | 56.1 | 55.1 |
| 47.1, then 47.2 | 46.1 | 56.2 | 52.2, 61.2 |
| 48.2 | 48.1 | 57.2 | 51.1, 57.1 |
| 49.1 | 45.1, 48.2, 52.1 | 58.1 | 57.2 |
| 49.2 | 46.2, 48.2 | 58.2 | 53.1, 56.1, 58.1 |
| 50.1 | 57.1 | 59.1 | 50.1, 58.2 |
| 50.2 | 48.2, 50.1, 52.1 | 59.2 | 55.2, 59.1 |
| 51.2 | 48.2, 51.1 | 60.1, then 60.2 | 59.1 |
| 52.1 | 46.2, 51.1 | 61.2 | 61.1 |
| 52.2 | 49.1, 51.1 | 62.1 | 54.1, 61.2 |
| 53.2 | 53.1 | 62.2 | 54.2, 62.1 |
| 54.1 | 53.1 | 63.1 | 48.2 |
| 54.2 | 53.2, 54.1 | 63.2 | 58.2, 63.1 |
| 55.1 | 51.1 | 64.1 | 59.1, 63.2 |
| 55.2 | 52.2, 62.2 | 64.2 | 64.1 |

On the dev PC (16 threads) at most 4 builders run at once, and at most 4 cargo runs with 4 jobs each. Start the ones that unblock most first: 51.1, 53.1, 57.1, 48.1 in step 2; 57.2, 54.1, 55.1 in step 3; 58.1, 56.1, 52.1 in step 4.

## Rules for all of them

- One run branch and one pull request to `main`. Each builder has its own local worktree and branch, and never pushes. Merge one at a time into the run branch, checks green after each merge. Push in batches, at the end of a step.
- "Files" is what the parallel steps rest on. A builder that needs another source file says so before touching it. Free for all: one-line `mod` additions, icons in `crates/app/src/assets.rs`, one-line registrations in `crates/cli/src/main.rs`, each phase's own section of the docs, `GLOSSARY.md` and `MANUAL-CHECKS.md`.
  - For the struct, `new`, `render` and dispatch functions of `crates/app/src/app.rs`, `settings_view.rs`, `terminal_area.rs`, `cards_panel.rs`, `ticker.rs`, `sidebar.rs`, `cards_model.rs` and `phone/api.rs`, each change is one self-contained call or field, plus import lines, except where order matters.
  - Two branches that both made such changes are merged by hand, and tests run after each merge.
  - The two exceptions where order matters keep one writer: the widths in `render` of `ticker.rs`, and the early returns of `handle` in `cards_panel.rs`.
- Pull request branches do not use `[skip ci]`.
- 44.2 adds every new settings key of this round, so no later sub-phase changes `crates/core/src/settings.rs`.
- Agents: `builder` (Sonnet) builds, `reviewer` (Sonnet) checks, `runner` (Haiku) runs the checks and reads CI, `finder` (Haiku) searches. "(haiku)" after a sub-phase means a builder on Haiku.
- Every sub-phase ends with fmt, and clippy and nextest for the crates it touched, green, docs updated and a local commit. The reviewer runs the targeted tests; the merger runs nextest `--workspace`, doctests, clippy `--workspace` and fmt once per merge batch. New window tests go into the sub-phase's own `crates/app/src/e2e/` file; screenshot baselines come from CI.
- No ordinary comments in new code, only doc comments. Nothing personal in source or tests.
- "Check first" items are done before building. If one fails, use the fallback named there; without one, stop and raise it.
- No test calls a model, GitHub, Tailscale or the network. Fakes stand in, on `PATH` or behind a trait. Real runs are opt-in by an environment variable, or by hand in `MANUAL-CHECKS.md`.
- Motion, sizes and accessibility follow [UI.md](../UI.md): 28 px targets, colour never alone, reduced motion.
- Every brief asks for the Issues block: what blocked or slowed the agent, CI and build ideas, what was hard to find, what it rebuilt by hand. A report without it is sent back. What is reported twice becomes work in the same plan.

## Running continue plan

Steps 4 and 5, and when to stop and ask, are under `continue plan` in [CLAUDE.md](../../CLAUDE.md#continue-plan).

- **Step 1.** Send a sub-agent to read `STATUS.md` and `docs/phases/README.md` (Phases 44 on: order, parallel steps, rules) and to check `git status`, `git log`, open `ci/` branches, worktrees and any `HANDOFF.md`; each builder reads only its own phase file. Finish half-done work first, else take the first unfinished sub-phase.
- **Step 2.** A sub-agent marks it in progress in `STATUS.md`.
- **Step 3.** One sub-agent per sub-phase: a `builder` (Sonnet; `model: "haiku"` for small contained work), then a `reviewer`; `runner` for checks and CI logs, `finder` for searches. Give each the sub-phase, the decisions that apply and these rules. Agents commit locally and never push. Run independent sub-phases in parallel only in separate git worktrees.
- **Step 6.** A sub-agent marks it done in `STATUS.md`; go on to the next without asking.

## Agent loop

- Targeted checks: builder, fixer and reviewer run `bash .github/scripts/check.sh` (`-p <crate>` for a targeted rerun, `-- <nextest args>` to filter). It checks the crates the change can affect, plus the repo's shape tests. `KILN_CARGO` names a wrapper to run in place of cargo.
- A command that may take over 150 s starts in the background and waits for its notice. No polling loops.
- The builder gives the reviewer the check command and its result. The full set runs once per merge batch.
- A brief carries the file list, the integration points and the tests already failing at the base commit.
- `check.sh` starts no new build on a machine while one of Kiln's CI jobs runs there; a build already running finishes and no runner is paused. Do not run cargo outside `check.sh` to get round it.
- The full set per merge batch is `bash .github/scripts/merge-batch.sh <branch[:title]>...`, run by the merger. It runs `check.sh --on build --workspace --steps fmt,clippy,test,doctest,smoke`, needs the Linux machine and is never green without it. No separate `cargo build` (nextest builds).
- Batch independent tool calls in one turn.
- Keep the main context small and start a fresh session per wave.
- One final report per agent, no progress messages.
- A reviewer starts from `git diff --stat`.
- A wait over 4 minutes runs targeted checks only.

## Settled with the user

- No recordings, no voice feature (Claude Code's `/voice` works), no Graphify, no AI director.
- Main Sessions keep Claude's own auto-compact. Kiln only suggests.
- WSL Sessions (Phase 43) stay out: dropped by the user on 2026-12-25, as they do not work in WSL.

## Decided while writing the plan

The user can change any of these:

- The label `agent-ready` counts only when the user set it. An agent that sets it raises a card instead (57.1).
- A Ticket without sub-Tickets is one unit of work. Ghosts do not split Tickets themselves; one that is too big comes back as a card.
- A pull request with no CI checks is never merged by Kiln (58.2).
- The sentence that allows merging into `main` is read from the base branch, so a Ghost cannot allow itself (58.2).
- When a Ghost waits on an answer, its process ends. The answer resumes the conversation, so waiting costs nothing (57.2).
- Phone notifications say what kind of thing waits, never code or card text, because Apple's or Google's servers carry them (64.2).

## When all steps are done

1. A full CI run on Windows, macOS and Linux, and the package workflow.
2. Redraw the overview artifact and the README pictures.
3. `STATUS.md`, `USER_GUIDE.md` and `MANUAL-CHECKS.md` read as one text.
4. The user installs the build, tries the manual checks and merges the pull request.
