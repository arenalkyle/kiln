# STATUS

_Last updated: 2026-12-24_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Formats: [docs/FORMATS.md](docs/FORMATS.md) · CLI: [docs/CLI.md](docs/CLI.md) · UI: [docs/UI.md](docs/UI.md) · CI: [docs/CI.md](docs/CI.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

## Done (on `main`)

- Phases 1 to 26 (Phase 26: comments out of `crates/`).
- Phases 27 to 42, all sub-phases: [PHASES.md](docs/PHASES.md#phases-27-to-43-parts-2-and-3-of-the-next-round). Includes PR #14 (build output capped, `cargo clean` after local builds).
- Part 4 (P4.1 to P4.6): [ADR-0013](docs/adr/0013-todo-medium-priority.md), [ADR-0014](docs/adr/0014-agents-raise-decision-cards.md).
- Self-hosted CI for Windows and Linux; macOS hosted ([CI.md](docs/CI.md)).

Not tried by hand: most screens, Part 4 cards, Phases 27 to 42 features.

## In progress (Phases 44 to 64)

- Run branch `ci/phases-44-64`: 41 of 42 sub-phases done: 44.1 to 64.1. 64.2: staying awake merged; phone notifications not built yet, approved. Also merged: selecting and copying Card text. No GUI smoke yet. Draft pull request to `main`.
- Last CI result: run 51677279896 on 491d951 failed (retro tests on Ubuntu, two Windows scroll tests, one clippy lint). Later commits await CI.
- 58.2: merged. Live trial in the private repo passed (PRs 1 and 2 left open). Open minors: `coming()` waits for a child the queue never starts; a PR can open while a sibling is re-reviewed; squash-merge commit listing; `ghost stop` on a sibling holds a PR with no card.

## Blocked

- Phase 43 (WSL Sessions): blocked.
- The overview artifact cannot be reached from the signed-in account.

## Next

1. Look at CI on `ci/phases-44-64`, then new screenshot baselines from CI (look at them first; search-box now uses a fixed date); README pictures; package workflow.
2. Build the 64.2 Web Push notifications ([Phase 64](docs/phases/64-phone-app.md)).
3. Then the next set of work (the separation and other work).

## User to do

- Decide: parent `agent-ready` over sub-Tickets; the `hard` label; Kit name clashes.
- Answer the two open Ghost hook cards (`kiln cards list`).
- Rerun the self-hosted runner setup scripts to install the stricter job gate. Until then, approve no fork run.
- Manual checks in [MANUAL-CHECKS.md](MANUAL-CHECKS.md) (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings, sounds, notifications).

## Watch

- Open issue: split, new-tab and restored shells of an added account run under the own login (fix before any release).
- WSL, git-bash and UNC home paths are not recognised (62.2), so the user name can be saved.
- The shared build cache (sccache) showed no new hits in the last two merge batches.
- `e2e::notify::a_typed_claude_that_rings_notifies_once` and `e2e::notify::a_permission_prompt_sounds_even_in_front_of_the_user` each timed out once in a full local run (cause not proven).
- `cdp::tests::the_newest_page_is_followed` failed once in Phase 20 (cause not proven).
- Rare `windows` smoke failure (`detach moved the scrolled-up viewport`).
- Changing Workspace from Settings still needs a system folder picker.
- Known limits: narrow grab area on dividers; no rubber band on virtualised lists or terminal scrollback; some motion effects missing (GPUI 0.3.0); no drag back into another window under Wayland.
