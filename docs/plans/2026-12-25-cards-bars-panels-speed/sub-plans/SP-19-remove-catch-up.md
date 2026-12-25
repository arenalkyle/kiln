---
id: SP-19
title: Catch up removed
kind: code
repo: kiln
model: sonnet
depends_on: [SP-18]
base_sha:
status: todo
---
## Goal
No Catch up button, panel section, command, setting or summary run is left, and an old settings file still loads.

## Read first
SPEC R-C3 and decision 004. Then only the places listed under Files; find each with `rtk grep -rniE "catch.?up|catchup|summary_command|brief_panel" crates docs README.md GLOSSARY.md MANUAL-CHECKS.md`. In that output, `brief_context`, `brief` as a Ghost's or agent's instructions, and "catch up" meaning an index catching up are not this feature.

## Files
Delete:
- `crates/app/src/brief_panel.rs`
- `crates/core/src/catchup/` (all files)
- `crates/cli/src/catchup.rs`, `crates/cli/tests/catchup.rs`

Modify, app (`crates/app/src/`):
- `main.rs`: `mod brief_panel;`
- `crates/app/src/app.rs:L1216`: the `toggle-brief` button and its import; the comment at L308
>                         .child(
- `cards_model.rs`: the `CatchUp` variant and its comment
- `cards_panel.rs`: the `brief` field and every use, the "Since you last looked" tab, the match arm, the module comment
- `terminal_window.rs`: `toggle_catch_up` and the comment at L548-550
- `terminal_area.rs`: only the comment on `brief_context`
- `settings_view.rs` (L99, L177, L211-215, L264), `crates/app/src/settings_view/registry.rs:L152`, `settings_view/sections/claude.rs`
>             summary_command,

Modify, core and cli:
- `crates/core/src/lib.rs`: `pub mod catchup;`
- `crates/core/src/dirs.rs:L127`: `catchup_file`
>     /// When each catch-up brief was last viewed: see `docs/FORMATS.md`, "Catch-up file".
- `crates/core/src/settings.rs`: the `summary_command` field and its default
- `crates/cli/src/main.rs`: `mod catchup;`, the `Catchup` command and its arm

Test: `crates/core/src/settings.rs`, `crates/cli/tests/sessions.rs`

Docs:
- `docs/CLI.md`: the command's row and the "Catch-up" section
- `docs/FORMATS.md`: "Catch-up file" and "Catch-up summaries"
- `docs/USER_GUIDE.md`: the mention at L9, the top bar list at L15, the "Catch up" section
- `docs/ARCHITECTURE.md`: `catchup/`, `brief_panel`, the `catchup` command group
- `MANUAL-CHECKS.md`: the "10.2 Catch-up brief" section and "open Catch up," near L502
- `README.md`, `GLOSSARY.md` (the "Catch-up brief" entry), `docs/PLAN.md:L39`
> - **Catch-up brief**: everything since last viewed, ≤ ~7 cards, grouped by theme, decisions and failures first. Facts first (ADR-style deterministic), short `claude -p` summary. Optional end-of-day variant.

## Interfaces
Consumes: SP-18's `settings.rs`. Produces, copied from PLAN.md:

```rust
// SP-19 removes: PanelTarget::CatchUp, brief_panel.rs, core catchup/, cli catchup.rs, Settings::summary_command
```

Decided here:
- `end_of_day_since` is used only by this feature and goes with the module.
- `cap_text` (in `result.rs`), `brief_context`, `run_job_hidden` and `assets/icons/history.svg` have other users and stay.
- The `(Some(wipe), None)` arm in `terminal_window.rs` stays: the panel is still opened with no origin.
- A `catchup.json` left on disk is not read and not deleted.
- `summary_command` in an old file lands in `extra` and is written back.
- `session_card_says_what_the_log_says_and_never_runs_the_summary_command` stays as it is.
- Phase history documents are not rewritten.

## Tests
- `an_old_summary_command_loads_and_is_kept` (R-C3), in `crates/core/src/settings.rs`: load `summary_command = "claude -p"` with `id_prefix = "AB"`: `unusable_keys()` is empty, `id_prefix == "AB"`, `extra["summary_command"]` is the string `claude -p`, and the saved text holds that line.
- `kiln_has_no_catchup_command` (R-C3), in `crates/cli/tests/sessions.rs`: `kiln catchup --json` exits 1 and stderr contains `unrecognized subcommand`.

The tests of the removed code are deleted with it.

## Steps
- [ ] Write the two tests; both fail.
- [ ] Remove the core module, `catchup_file` and the setting; then the CLI command and its test file; `cargo nextest run -p kiln-core -p kiln-cli -j 4` passes.
- [ ] Remove the app's button, section, panel and setting row, and the name from `keys!`; clippy with `-D warnings` passes with no `allow` added.
- [ ] Update the docs.
- [ ] Run the grep of "Read first" again: what is left is only the excluded meanings, phase history, the plans folder, the kept test and the new tests.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- The order, hiding and drawing of the other top bar buttons (SP-23).
- The one card button (SP-24) and any other card panel change.
- Renaming or removing other panel sections.

## Stop and report when
Standard.
