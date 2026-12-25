---
id: SP-17
title: rtk measured against Kiln's trimming
kind: docs
repo: kiln
model: sonnet
depends_on: [SP-01]
base_sha:
status: todo
---
## Goal

The owner gets repeatable figures on what reaches the model with `rtk`, with Kiln's trimming, with both and with neither, and a recommendation.

## Read first

Read only these.

- SPEC.md R-V1; decisions 019 and 036.
- `crates/hook/src/main.rs` L244-270 (`print_trimmed`, `run`): `kiln-hook` trims when `KILN_SESSION`, `KILN_DATA_DIR` and `KILN_TRIM_OUTPUT_CHARS` are set and stdin is a `PostToolUse` event.
- `crates/hook/src/trim.rs` L35-100 (input fields; output `hookSpecificOutput.updatedToolOutput` with `stdout` and `stderr`; nothing printed when nothing is trimmed). `crates/hook/src/trim_tests.rs` L9-20 shows the event.
- Pattern: `.github/scripts/macos-crash-reports.py` (standard library Python).

## Files

- Create: `.github/scripts/measure-trim.py`
- Create: `findings/SP-17-rtk.md`, `findings/SP-17-notes.md` (in the plan folder)
- Modify: `docs/speed-tracking.html` (data block only, when the file is there)

## Interfaces

- Consumes: from SP-01, `docs/speed-tracking.html`, data block key `areas`: `[{"name", "rows": [{"m", "base", "cur", "status"}]}]`, a value being `{"v", "u", "k", "note"}`.
- Produces: `measure-trim.py --hook <kiln-hook> --rev <commit> [--transcripts <dir>]... [--out <json>]` and `--self-test`. It prints a Markdown table and totals, never command output or transcript text.

## Tests

In `--self-test`, inside the script.

- `tokens_are_characters_by_four` (R-V1): 4001 characters, then 1000.
- `a_failed_command_is_not_trimmed_by_kiln` (R-V1): raw 20000 characters with exit 1, then Kiln's figure is 5000, the same as raw.
- `transcript_totals` (R-V1): a made-up transcript of five calls: `rtk git status` fine; `git push` refused (`Permission for this action`); `cargo build` error `Exit code 101`; `cargo build` fine; `rtk git status` fine. Then calls 5 (with rtk 2, without 3), refused 1, failed 1, repeated 2.
- `no_text_leaves_the_transcripts` (R-V1): the made-up commands hold the word `zzmarker`; the printed output does not.

## Steps

- [ ] Write the script with the self-test first; `python .github/scripts/measure-trim.py --self-test` ends with `ok`.
- [ ] Fixed command list, run in the repository through Git Bash at `--rev`: `git status`; `git log -n 200 <rev>`; `git log --stat -n 40 <rev>`; `git diff <rev>~20 <rev>`; `ls -R crates`; `find crates -name "*.rs"`; `grep -rn "pub fn " crates/core/src`; `cat crates/core/src/settings.rs`; `cargo clippy -p kiln-core --all-targets -j 4`; `cargo nextest run -p kiln-core -j 4`. Run the two cargo commands once before measuring, so every variant sees a warm build.
- [ ] Four variants per command: raw; `rtk <command>`; raw through the hook; `rtk` output through the hook. Hook env: `KILN_SESSION=measure`, `KILN_DATA_DIR` a temporary folder, `KILN_TRIM_OUTPUT_CHARS=8000`. A command that exits non-zero keeps its figure in the hook columns. Record characters / 4 and seconds (the hook's time added to the command's).
- [ ] Transcript totals: each `.jsonl` under `--transcripts`, sub-agents included; per `Bash` or `PowerShell` call, split by whether the command starts with `rtk`: calls, refused (error text of a permission or auto mode denial; count the strings found to confirm the list), failed (any other error), repeated (same command already in that file), median seconds from call to result.
- [ ] Build `cargo build -p kiln-hook -j 4`, run the script on this repository's transcripts.
- [ ] Write `findings/SP-17-rtk.md`: how it was measured, both tables, one recommendation (keep, limit or remove `rtk`, against the figures) and what it would change in the owner's settings. Change no setting.
- [ ] Add an area `Command output` to the page: rows "Tokens reaching the model, 10 commands" for `rtk`, Kiln and both (`base` raw, `cur` the variant), then refused, failed and repeated calls (`base` without `rtk`, `cur` with). If the page is not there yet, put the area's JSON into `findings/SP-17-notes.md` for SP-47.
- [ ] Last: the self-test passes and `git diff --stat` shows only the files above.

## Gate
The self-test. No Rust changes.

## Report
Standard.

## Out of scope

Changing trim rules, hooks, Kiln settings or the owner's settings. A test with agents. Committing raw outputs or anything from a transcript but numbers.

## Stop and report when
Standard. Also stop when `rtk` is not installed.
