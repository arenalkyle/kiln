# STATUS

_Last updated: 2026-12-24_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Formats: [docs/FORMATS.md](docs/FORMATS.md) · CLI: [docs/CLI.md](docs/CLI.md) · UI: [docs/UI.md](docs/UI.md) · CI: [docs/CI.md](docs/CI.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

## Done (on `main`)

- Phases 1 to 26 (Phase 26: comments out of `crates/`).
- Phases 27 to 42, all sub-phases: [PHASES.md](docs/PHASES.md#phases-27-to-43-parts-2-and-3-of-the-next-round). Includes PR #14 (build output capped, `cargo clean` after local builds).
- Part 4 (P4.1 to P4.6): [ADR-0013](docs/adr/0013-todo-medium-priority.md), [ADR-0014](docs/adr/0014-agents-raise-decision-cards.md).
- Self-hosted CI for Windows and Linux; macOS hosted ([CI.md](docs/CI.md)).

Not tried by hand: most screens, Part 4 cards, Phases 27 to 42 features.

## In progress

- Run branch `ci/phases-44-64` (Phases 44 to 64). Merged there: 44.1, 44.2, 45.1, 45.2, 46.1, 47.1, 48.1, 48.2, 50.1, 51.1, 53.1, 53.2, 54.1, 57.1, 61.1, plus new screenshot baselines and CI test fixes. No pull request yet.
- CI run 51636643873 on e9327d6: smoke and lint green, tests red (9 screenshot mismatches on Linux and macOS; macOS `e2e::closing::a_working_claude_is_asked_about_and_idle_things_are_not`; Windows dubious ownership in the shared `C:/Users/Public/kiln-shots`). Green on all three only up to 44.2.
- In review: 46.2, 57.2. Building: 51.2, 54.2. Fixing: 61.2, 63.1. Each on its own local branch, not pushed.

## Blocked

- Phase 43 (WSL Sessions): blocked.

## Next

- [Phases 44 to 64](docs/phases/README.md): confirm CI; merge 46.2, 57.2, 51.2, 54.2, 61.2 and 63.1; then step 3 of [docs/phases/README.md](docs/phases/README.md).

## User to do

- Rerun the self-hosted runner setup scripts to install the stricter job gate. Until then, approve no fork run.
- Manual checks in [MANUAL-CHECKS.md](MANUAL-CHECKS.md) (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings, sounds, notifications).

## Watch

- `e2e::notify::a_typed_claude_that_rings_notifies_once` and `e2e::notify::a_permission_prompt_sounds_even_in_front_of_the_user` each timed out once in a full local run (cause not proven).
- `cdp::tests::the_newest_page_is_followed` failed once in Phase 20 (cause not proven).
- Rare `windows` smoke failure (`detach moved the scrolled-up viewport`).
- Changing Workspace from Settings still needs a system folder picker.
- Known limits: narrow grab area on dividers; no rubber band on virtualised lists or terminal scrollback; some motion effects missing (GPUI 0.3.0); no drag back into another window under Wayland.
