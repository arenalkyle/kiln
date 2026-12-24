# Phase 55: Smaller contexts

Measured on the user's transcripts of 2026-12-17 to 23, at list prices: output 28% of the cost, storing and re-reading context the rest. Text from shell commands was 73% of all tool results, and `sed`, `cat` and `grep` 72% of that. RTK, which the user runs, shortens `git` output and leaves those three as they are.

## 55.1 Trim long command output (builder)
- Files: `crates/hook/src/main.rs`, new `crates/hook/src/trim.rs`, `crates/core/src/session/launch.rs` (environment, hook entry), `docs/FORMATS.md`, `docs/USER_GUIDE.md`.
- The hook already runs on `PostToolUse`. For `Bash` and `PowerShell` results over the limit it saves the whole output to `<local app data>/output/<session>/<n>.txt` and answers with `updatedToolOutput`, the shorter text in the tool's own shape (`stdout`, `stderr`, `interrupted`, `isImage`).
- What stays, by what the command is:
  - **Reading a file or searching** (`cat`, `sed -n`, `head`, `grep`, `rg`): the first part, whole lines, then `[Kiln: lines 1 to 180 of 412 shown. The rest: <path>]`. Never a middle cut out without a mark.
  - **Everything else:** the first 40 lines, every line that looks like an error or a failure with 2 lines around it, the last 40, and a mark at every gap with the count of lines left out.
  - A command that reads a saved output file is never trimmed.
- `trim_output_chars` (8000) and the switch reach the hook through the environment. The exit code and `stderr` under the limit are never changed.
- The hook's rules hold: no dependencies, bounded time, always exit 0. If anything goes wrong, or a file cannot be written, it says nothing and Claude gets the full output.
- Saved outputs are deleted after 7 days or over 500 MB. They may hold secrets: same folder permissions as the event log, and the user guide says so.
- The event log keeps what it keeps today; check detection (Phase 21) reads the untrimmed response.
- **Check first:** replay the limit on recorded transcripts (a script in the scratch folder, nothing kept): characters saved, and how often Claude read more of the same file right after. If more than 1 in 5 trimmed reads is followed by a read of the missing part, raise the limit for reading commands. Compare with RTK alone and with both. Also check that RTK's `updatedInput` and this hook work in one call.
- Tests: each kind of command, also behind `cd x &&`, pipes and `rtk`; UTF-8 on a cut; binary output; one line of 1 MB; a full disk; time for 5 MB of output under 200 ms.
- Done when: a `cargo nextest` run of 3,000 lines that exits 0 (for example through a pipe) reaches Claude with every failure and under the limit. Output from failing commands is not trimmed (accepted by the user).

### Check first: results (2026-12-24)
- Replay of 564 local transcripts, 12,753 shell calls, 41.8 M characters of results. At a limit of 8,000, trimming saves 9.6 M (23%): 7.0 M on reading commands, 2.7 M on the rest. The transcripts were recorded with RTK on: `rtk gain` reports 664 k tokens (about 2.7 M characters) saved by RTK alone, so both together save about 12 M.
- A read of the missing part cannot be seen in a recording, where nothing was missing. Of 1,302 reading results over the limit, 5 (0.4%) were followed by an edit of text beyond the cut: a lower bound. Another read of the same file came within 6 calls after 83%, and at much the same rate at 12,000, 16,000 and 24,000 (83%, 79%, 83%), so it is how Claude reads and not a result of length. The limit stays at 8,000.
- RTK's `updatedInput` and this hook's `updatedToolOutput` work in one call (Claude Code 2.1.358, real trial).
- A command that exits non-zero raises `PostToolUseFailure`, whose result a hook cannot replace (same trial). So a failing `cargo nextest` run is trimmed only when the command itself exits 0 (for example through a pipe). There is no fallback; the user accepted this.

### Decisions
- Reading commands are `cat`, `head`, `sed -n`, `grep`, `rg`, `Get-Content`, `gc`, `type`, `Select-String`, `rtk read`, or a pipeline that ends in a search. A line with several commands counts as reading only when all of them do.
- When the lines to keep exceed the limit: the last 10, then lines a tool reports as failures, then other lines naming one, then the end, the start and the surrounding lines. The mark says how many did not fit. Lines of passed tests never count as failures.
- Lines over 500 characters are cut, with a mark, outside reading commands.
- When Claude Code has saved a long output itself, the hook trims that file's full text.
- The saved outputs are swept at each Session start.

## 55.2 Continue fresh (builder)
- Files: new `crates/core/src/fresh.rs`, `crates/app/src/live_card.rs`, `crates/app/src/ticker.rs`, `crates/app/src/terminal_area/launch.rs`, `settings_view/sections/tokens.rs`, `e2e/fresh.rs` (new), `docs/USER_GUIDE.md`.
- Suggested, never forced, when a Claude Session is idle and either
  - its context is over 200k tokens (`fresh_suggest_tokens`, or the model's own value), or
  - its cache has expired and its context is over 100k: the next message stores it all again.
- The suggestion is a quiet button at the context meter in the status bar and on the Session card: "Continue fresh", with "next message re-reads 240k tokens" in the tooltip. Once per Session and reason; closing it is remembered.
- A press starts a new Session beside the old one, in the same folder, account, model and Ticket. Its first message is put in the prompt and not sent, so the user can add to it.
- That message is built by Kiln without a model, at most 6,000 characters: the Ticket and its Working Doc's path, the last three things asked, Claude's last message, its open task list, changed files with line counts, the latest check result, open cards. Each part names where the rest is. A part that is not known is left out.
- The old Session is left as it is, marked "Continued in Session 4".
- Tokens section: both limits, a value per model, trimming, model per job (56.1).
- Tests: the text for a full, an empty and a huge Session; both reasons; not while working or waiting.
- Done when: the message of a real long Session lets a new one name the next step without reading the old transcript (by hand).

### Decisions
- The context's tokens are the statusline's `current_usage`: input, cache creation and cache read. A per-model limit is keyed by the model ID without its context or date suffix; `--model` gets the ID as reported.
- Idle means the turn is over with no permission prompt or open tool call; an idle prompt that waits for input counts.
- Closing hides the reasons that hold at that moment. What is closed and continued is in `fresh.json` (docs/FORMATS.md).
- The message is pasted when the new Session can take a delivery, and dropped if the Session did not start or ended, or, with a notice, if the user typed or pasted into it first.
- Settings takes the limits per model as one `model = tokens` per line.
