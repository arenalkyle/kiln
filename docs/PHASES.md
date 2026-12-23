# Kiln: phases

Each phase splits into two sub-phases (N.1, N.2), each about half a context, one sub-agent each. Build, test and lint pass before hand-off. Plan: [PLAN.md](PLAN.md).

## Phase 1: Spike (go/no-go for GPUI)
- **1.1** GPUI window with a terminal (`alacritty_terminal` + `portable-pty`): pixel-smooth scrolling, scrollback stable while output streams, Claude Code TUI with mouse/wheel; tab detach to a new window and re-dock without losing state.
- **1.2** Markdown card render, on-demand `wry` webview for an HTML file, CDP screencast of a Chromium page in a panel. CI builds on Windows, macOS, Linux. **Gate**: pass all criteria on all three OSes, or switch to Tauri (ADR-0001 fallback) and re-plan.

## Phase 2: Foundations
- **2.1** Cargo workspace (`core`, `app`, `cli`, `hook`), lint/test/CI matrix, settings file in OS-standard dir, Workspace model and `.kiln/` layout.
- **2.2** First-run screen (pick/create Workspace) and Settings screen (Workspace path, ID prefix, agent command, reviewer CLI, retention days, external prefixes + URL templates).

## Phase 3: Tickets core
- **3.1** Ticket file format: round-trip-safe parse/write, IDs with locked counter, children, dependencies, Ready, legacy state mapping.
- **3.2** SQLite index (rebuild + file watcher), duplicate-ID renumbering, `kiln` CLI: `create`, `list`, `ready`, `show`, `update`, `comment`, `close --reason`, all with `--json`.

## Phase 4: Terminal shell
- **4.1** Pty service in `core`; split panes, tabs, saved layouts.
- **4.2** Multi-window: detach any tab to a window and back; scrolling regression tests from the spike.

## Phase 5: Sessions
- **5.1** `hook` binary (never blocks, never fails), event log store, Session lifecycle, binding to Ticket / External ticket (ID detection) / Scratch.
- **5.2** Primer at SessionStart; drift detection → Decision card (card model minimal here).

## Phase 6: Tickets UI and Working Doc
- **6.1** Light ticket list (Ready, In Progress, Done retention), quick-create, ticket detail with short comments.
- **6.2** Header chips for running Sessions; Working Doc (markdown viewer with light edits, HTML in webview, optional URL, open in editor); External ticket stubs.

## Phase 7: Git
- **7.1** Start/end snapshots, session and whole-ticket diffs, optional worktree per Ticket, shared-checkout warning.
- **7.2** Diff sidebar (sessions per Ticket) and file activity log (read/edited, click → diff or open).

## Phase 8: Cards and Ticker
- **8.1** Decision and Info card rendering, session result toggle per Ticket, attach result to Working Doc.
- **8.2** Ticker: running sessions, usage, blocked calls, card badges.

## Phase 9: Review
- **9.1** Reviewer runner (Codex CLI / Copilot CLI), fixed prompt, JSON findings schema → Decision cards.
- **9.2** Accept/dismiss; accepted findings sent to the working agent's terminal.

## Phase 9A: Faster, better tests (before Phase 10)
- **9A.1** `cargo-nextest` locally and in CI (hung tests killed, no retries that hide flakes). Split `--smoke` into independent scenarios that can run in parallel; injectable clock for the delivery waits. Record times before and after (2026-12-21, Windows: test binaries about 21 s, smoke 54 s).
- **9A.2** Headless e2e with GPUI's `HeadlessAppContext`: drive real flows and compare screenshots. If it does not work on all three OSes, say so and keep `--smoke`.

## Phase 9B: UI pass (before Phase 10)
- **9B.1** Kiln design tokens (colour, type, spacing, radius, motion) replacing the stock theme; shared motion helpers for `docs/UI.md`. GPUI 0.3.0 seems to have no element blur: use the closest version.
- **9B.2** Restyle sidebar, cards and session header, then check every other screen against `docs/UI.md`. Compare screenshots with github.com/anomalyco/rune; the user decides whether a Rune trial of one screen with a live terminal is needed. Stay on GPUI until then (ADR-0003).

## Phase 10: Catch-up brief
- **10.1** Fact gathering since last viewed, theme grouping, decisions and failures first.
- **10.2** `claude -p` summaries, card cap, brief UI, optional end-of-day variant.

## Phase 11: Scripts
- **11.1** Detect long or repeated command paths and multi-hop lookups from the event log.
- **11.2** Decision card → save to `scripts/` with machine tag; generated skill listing Scripts; Primer references it.

## Phase 12: Playwright panel
- **12.1** Kiln-launched Chromium with debug port; wire the agent's Playwright MCP via `--cdp-endpoint`.
- **12.2** Screencast panel beside the Session's terminal with take-over input; headed fallback.

## Phase 13: Distribution
- **13.1** Installers for Windows, macOS, Linux via GitHub Actions releases.
- **13.2** README, first-run polish, user docs.

## Phase 14: Sessions (14 to 19: [UI-OVERHAUL.md](UI-OVERHAUL.md), read it first)
- **14.1** ADR and glossary for the new Session meaning and the removals. Remove worktrees (with the shared-checkout card) and saved or restored layouts.
- **14.2** Far-left Session bar: Claude and Shell buttons, numbering, start folder.

## Phase 15: Panes and launch
- **15.1** Remove Detach. Drag to split, tab, grid, resize, new window and re-dock.
- **15.2** Launch with no terminals in the last Workspace, remembered window and sidebar state, small terminal header.

## Phase 16: Tickets and look
- **16.1** Tickets off by default; grouped collapsible sidebar, header chip, Working Doc.
- **16.2** Restyle to the artifact. Three logo SVGs for the user to pick (stop and ask), then app icons.

## Phase 17: Diff sidebar
- **17.1** Verify shell folder reading. Track repos per Session; group by repo and path.
- **17.2** Commit selector, PR base via `gh`, unfold in place, open as tab, Review only with a reviewer.

## Phase 18: Files
- **18.1** File tabs: syntax colour, save, markdown preview, external editor.
- **18.2** Open from diff rows, Working Doc and terminal paths; Ctrl+P quick-open.

## Phase 19: Status bar, cards, activity
- **19.1** One card panel grown from the chip, Catch-up inside it, empty features hidden.
- **19.2** Usage via statusline with cost fallback; activity feed.

## Phase 20: Feedback round 2 (user, 2026-12-22)
- **20.1** Terminal and layout: Shift+Enter newline, normal copy/paste/editing keys, scrollbar in Claude Sessions, icon-only Claude and Shell buttons side by side, Session bar as the only tab list, one status bar with usage, cache countdown, folder and branch.
- **20.2** Todo list (`todo.md`), title-bar button look, 50-minute idle alert (red blink, notification, sound), permission sound. Then README and artifact with the real look; Progress and Overhaul tabs removed from the artifact.

## Part 4: P4.1 to P4.6 (user, 2026-12-23), before Phase 21
What was asked: [next-round.md, Part 4](next-round.md#part-4-terminal-status-bar-todo-and-card-fixes-asked-by-the-user-2026-12-23). Its P4.5 is two phases here: P4.5 (core and CLI) and P4.6 (app).

| Step | Sub-phases | Runs in parallel |
| --- | --- | --- |
| 1 | P4.1.1, then P4.1.2 | no, and on `ci/part-4` before the rest |
| 2 | P4.2.1, P4.3.1, P4.4.1 | yes |
| 3 | P4.2.2, P4.4.2, P4.5.1 | yes |
| 4 | P4.3.2 (needs P4.2.2 and P4.3.1), P4.5.2 (needs P4.5.1) | yes |
| 5 | P4.6.1, then P4.6.2 | no |

Parallel ones share no source file. They may touch different sections of `docs/FORMATS.md`, `docs/CLI.md`, `docs/UI.md`, `docs/USER_GUIDE.md` and tests in `e2e/shots.rs`: merge one at a time. A UI change moves the screenshot baselines in `docs/screenshots/`; take the new ones from CI, never from a local run. Every sub-phase ends with build, nextest, clippy and fmt green, its docs updated and a local commit.

### P4.1 Scrollback of a Claude run
Decided: each run gets its own emulator, swapped inside the terminal. The fallback (`claude_scrollback` off by default) is not taken, as it loses the real scrollbar; the setting stays as the user's way out.

Measured on 2026-12-23 with Claude Code 2.1.357, PowerShell and the vendored ConPTY (classic renderer):

- **Start:** `ESC[?2004h ESC[?2031h ESC[?1004h` arrives about 20 ms before the first drawn character. The status query `OSC 7501;?` comes about 120 ms after it, and hook events and the process list later still. So `?2031h` marks the start and the others only confirm it.
- **Exit:** the cursor moves below the UI, then one write holds `?2031l`, the other mode resets and `OSC 7501;state=clear`. The shell's `OSC 9;9` and prompt follow about 400 ms later.
- **ConPTY keeps its own screen.** After the exit PSReadLine draws at absolute rows counted from where Claude left the cursor (`ESC[30;5H`), so on Windows the restored shell screen must have its cursor on that row.

- **P4.1.1 Own screen in core** (sonnet)
  - Files: `crates/core/src/terminal/model.rs` (`TermModel`), `status.rs` (`StatusScanner`, `Found`), `mod.rs` (`Inner::feed`, `TerminalHandle::{set_claude_seen, set_agent_phase, write_user, resize}`), new `terminal/run_screen.rs` for the state and its pure rules.
  - Scanner: also reads CSI private modes. `Found::RunStart` for a `?...h` list holding 2031, `Found::RunEnd` for `?...l` holding it, `Found::Prompt` for `OSC 9;9`, `OSC 7` and `OSC 133;A`, each with the offset just past it, also when split across reads. Today's signals do not change.
  - Start: on `RunStart` on the main screen, park the shell's `Term` and make a new one: same size, same scrollback limit, same writer and title, blank, cursor where the shell's was. Carry over bracketed paste and the hidden cursor, which Claude sets just before the marker. On the alternate screen (tmux, vim) do nothing.
  - Confirm: by any `OSC 7501` from the program, `runs_claude()`, or `set_claude_seen(true)`. Until then keep the bytes since the start (at most 1 MiB). Not confirmed after 10 s, at the cap, or at `RunEnd`: feed them to the shell's `Term` and drop the new one, so another program that uses mode 2031 loses nothing.
  - End: on `RunEnd`. Without one (Claude killed), on `Prompt`, or when the process list no longer shows Claude; in that last case copy the text of the cursor's line over, as the prompt was already drawn. Bytes after the marker go to the shell's `Term`, first reset with `ESC[0m`, `?2004l`, `?25h`. A resume hint printed after the exit therefore shows in the shell, as in any terminal.
  - Row alignment, Windows only (a `bool` argument, so tests cover both): put the shell's cursor on the row and column where the run's was. Row lower down: grow and shrink the `Term` to pull lines from history, then `CSI n T` for what history could not fill. Row higher up: `CSI n S`. Elsewhere the shell's cursor stays where it was.
  - Pause: Ctrl+G (external editor) and Ctrl+Z also send `RunEnd`. Keep the ended run's `Term` and bring it back on the next `RunStart`, unless in between came a `Prompt`, user input on the main screen, or the process list without Claude; then start a new one. After Ctrl+Z and `fg` the run starts with an empty scrollback; accepted.
  - Resize both `Term`s. `history_size()` leaves out the blank rows above the run's first line. Add `TermModel::screen_epoch()`, bumped on every swap.
  - Tests: unit tests on `TermModel` with the sequences above: scrollback holds only the run; the shell's text and history are back after it; split markers; resize during a run; both alignments, with and without history; replay of an unconfirmed run; killed run; pause and resume; start on the alternate screen. One pty test in `crates/core/tests/` with a fake program, in the style of `terminal_scroll.rs`.
  - Done when: those pass, and a program that sends none of the markers gives byte-identical results to before.
- **P4.1.2 Wiring and a real Claude** (sonnet)
  - Files: `crates/app/src/terminal_view.rs` (scroll, drag and selection state), `crates/app/src/terminal_area.rs` (`start_headers`, the call to `set_claude_seen`), `crates/core/src/session/launch.rs` (`PreparedSession::attached`), new `crates/core/tests/real_claude_screen.rs`, `crates/app/src/e2e/scroll.rs`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`, `docs/FORMATS.md` (`claude_scrollback` text).
  - When `screen_epoch()` changes the view drops its sub-line offset, a drag in progress and the selection, and shows the live screen. The scrollbar then needs no change.
  - The process list must say "gone" also for `claude` typed by hand: check that `set_claude_seen(false)` reaches the end rule within two header polls, and `AgentPhase::Exited` at once.
  - Review delivery reads the screen in front (`deliver.rs`, `TermFacts`): check that nothing is pasted into the shell between `RunEnd` and the process ending.
  - Real test: runs only with `KILN_REAL_CLAUDE=1` and `claude` on `PATH`, else prints why and passes (as `crates/hook/tests/real_claude.rs`). Start the default shell, print three lines, type `claude`, wait for the run's screen, check that its scrollback has no `claude` command line, type `/exit`, check that the three lines and a working prompt are back (`echo` answers on the right row). No prompt is sent, so it costs nothing. Run it in the repository, which is already trusted. Also with `--resume` cancelled by Esc.
  - e2e with a fake Claude: scrollbar length during and after a run, selection cleared, a split resized during a run.
  - Done when: the real test passes on the Windows dev PC, and `MANUAL-CHECKS.md` lists a long conversation, Ctrl+G, `/clear`, `claude --resume` and Ctrl+C twice.

### P4.2 Session bar and the folder line
- **P4.2.1 Numbers only, smaller buttons** (haiku)
  - Files: `crates/app/src/session_bar.rs` (`render_button`, `BUTTON_ICON`, `SPARK_ICON`, `entries`, `render_entry`, `short_label`), `crates/app/src/e2e/bar.rs`, `docs/UI.md`.
  - A terminal's entry shows its mark and number, no text. The tooltip has the kind, title, folder and Ticket. File, diff and document tabs keep their titles. Remove `short_label` and its test. The accessible name is "Claude 3" or "Shell 2".
  - Entries stay one per row at full width, so dragging, the `x`, the globe and the idle ring do not change.
  - Buttons: visible height 24 px, icons 14 px (shell) and 18 px (spark), side by side at the left instead of stretched. The hit target stays 28 px high and at least 28 px wide.
  - Tests: entry labels per kind, tooltip text, hit size.
  - Done when: no folder, title or Ticket text is on a terminal's entry, and the bar's e2e tests pass.
- **P4.2.2 The folder shows in one place** (sonnet)
  - Files: `crates/app/src/terminal_window.rs` (`render_pane`), `crates/app/src/terminal_header.rs` (`Header`), `crates/app/src/ticker.rs` (`Place`, `place_label`, `render_place`), `crates/app/src/e2e/status_bar.rs`, `docs/UI.md`.
  - The user's request of 2026-12-23 names the terminal header, which was removed on 2026-12-22. The newer request wins: each pane with a terminal in front gets one quiet line above it, 20 px high, caption size, muted: folder, then branch. Nothing else goes there: no title, number or buttons. Panes with a file, diff or document have none.
  - Remove `Place::Folder` and `Place::Branch`. The Ticket and Working Doc buttons stay in the status bar.
  - The line is always there for a terminal, empty until the folder is known, so the terminal does not resize when it arrives. A long folder loses its middle (`FOLDER_NAMES`), the full path is in the tooltip, and the branch is dropped first.
  - A press on it focuses the pane. The shade of an unfocused pane covers it too.
  - Tests: two panes show two folders; the status bar has neither; the grid's row count is right with the line.
  - Done when: folder and branch appear once per pane and nowhere else outside tooltips, and `docs/UI.md` ("Terminals" and "Status") says so with the date.

### P4.3 Status bar
- **P4.3.1 Usage per model in core** (sonnet)
  - Files: `crates/core/src/usage.rs` (`Tokens`, `Sample`, `parse_transcript_line`, `Transcript::ingest`, `UsageStore::{load, save, refresh, report}`, `UsageReport`, `SessionUsage`), `crates/core/src/usage/limits.rs` (`Reported`, `status_of`, `Cost`), `crates/core/src/usage/tests.rs`, `crates/cli/src/usage.rs`, `docs/FORMATS.md` ("Usage file", "Statusline snapshots"), `docs/CLI.md`.
  - Model: `message.model` of each assistant line; missing or `<synthetic>` counts as `unknown`. `UsageReport.models` and `SessionUsage.models`: model ID to `Periods`.
  - Sub-agents: Claude Code writes them to `<transcript without .jsonl>/subagents/*.jsonl`. Kiln does not read those today, so a Haiku sub-agent would never show. Read them as part of the same Session.
  - `Tokens::input_all()` = input + cache write + cache read. `Tokens::efficiency()` = cache read / `input_all()`, `None` when that is 0.
  - Cost per model: Claude Code reports cost per Session, not per model. Give each increase to the model in that same snapshot (`model.id`), and mark it approximate: a sub-agent's cost counts for the main model. No price table in Kiln.
  - Limits per model: none today. Show one only if the statusline payload has it; read nothing speculative.
  - Local format, still `"v":1`: a sample row gets a 7th element (model or `null`), a cost sample a 3rd. A transcript entry with a 6-element row is read again from the start once when its file exists, else kept as `unknown`. An older Kiln ignores the extra elements.
  - `kiln usage --json` gets `models` (total and per Session) and `efficiency`; existing keys stay.
  - Tests: two models in one transcript, a streamed message counted once, sub-agent files, an old file read again and one whose transcript is gone, efficiency with zero input, cost split when the model changes.
  - Done when: `kiln usage --json` shows the models, and per-model totals add up to the old totals.
- **P4.3.2 The bar and its table** (sonnet, after P4.2.2 and P4.3.1)
  - Files: `crates/app/src/status_bar_model.rs` (`SegmentKey`, `Segment`, `segments`, `fit`), `crates/app/src/ticker.rs` (`render_segment`, `measure`), new `crates/app/src/usage_panel.rs`, `crates/app/src/e2e/status_bar.rs`, `crates/app/src/smoke/ticker.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - Groups in this order, a thin rule between them, none beside an empty group:
    1. Limits: a bordered box each for 5h and 7d, holding label, meter, percentage and reset time.
    2. Spend: the spend limit in the same box, cost today, Session cost.
    3. Tokens today: `in 1.2M`, `out 48k`, `eff 91%`. `in` is `input_all()`; its tooltip splits it in three. The `eff` tooltip: "Cache reads as a share of all input tokens (input + cache write + cache read)."
    4. Models used today, by short name, most tokens first, at most three, then "+n".
    5. The rest: context, cache time, lines. The focused Session's model is marked in group 4, not repeated.
  - `TokensToday` and `TokensWeek` leave the bar; the table has them. In a narrow window the parts drop in this order: lines, Session cost, models, reset times, tokens, cost today, cache, spend, 7d, context, 5h. A box drops its reset time first and is otherwise whole or gone.
  - A click on groups 3 or 4 opens the table, grown from the bar as the card panel is (`Ticker::anchor`): rows per model, then per Session (number, else short ID) with its models; columns in, out, cache read, efficiency, cost (about), for today, 5h window and 7 days. Esc or a click outside closes it. One panel at a time.
  - Tests: group order and rules, `fit` per width, tooltips, names of unknown models, table rows. e2e opens and closes it.
  - Done when: each percentage sits in a box with its own label, and a 900 px window has no overlap.

### P4.4 Todo priorities
- **P4.4.1 Medium in the file and the CLI** (haiku)
  - Files: `crates/core/src/todo.rs` (`Band`, `Band::title`, `Kind::of`, `TodoDoc::section`, the heading list for an empty file), `crates/core/src/todo/tests.rs`, `crates/cli/src/todo.rs`, `crates/cli/tests/todo.rs`, `docs/FORMATS.md` ("Todo list"), `docs/CLI.md`. In `app` only the rename `Band::Normal` to `Band::Medium` (`todo_panel.rs`, `e2e/todo.rs`).
  - Rules: [ADR-0013](adr/0013-todo-medium-priority.md). `parse_quick_add` takes `!high`, `!medium`, `!normal` and `!low`.
  - Tests: a `## Normal` file is byte-identical after an edit except for the edited item; both headings; a new file has `## Medium`; `--normal` still works; JSON says `"medium"`.
  - Done when: no write turns `## Normal` into `## Medium`.
- **P4.4.2 Selector and colours** (sonnet)
  - Files: `crates/app/src/todo_panel.rs` (`TodoPanel::new`, `quick_add`, `render_list`, `render`, `parse_quick_add`), `crates/app/src/tokens.rs` (beside `alert_red`, and `text_colours_are_readable`), `crates/app/src/e2e/todo.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - Right of the quick-add box: one control of three segments H, M, L, each with a tooltip and an accessible name with the full word, at least 28 px each. Medium at first; it keeps the last choice until the panel closes. Up and Down in the box change it. A typed `!low` wins for that line and does not move the control. The placeholder no longer mentions `!high`.
  - `tokens::priority_high`, `priority_medium`, `priority_low` for dark and light. Start from `#FF6B5E`, `#F2A03D`, `#D9E04A` (dark) and `#B3261E`, `#A84B00`, `#6F6200` (light) and adjust until the tests pass: at least 4.5:1 on the panel's background in both themes, and medium and low at least 25 degrees of hue apart. Medium must also differ from the orange accent.
  - Colour goes on the group heading and the chosen segment. The word always stays beside it; rows keep their text colour.
  - Tests: contrast and hue, choice then Enter, typed priority wins, Up and Down.
  - Done when: a High item can be added without typing `!`.

### P4.5 Decision cards: raising and answering
Rules: [ADR-0014](adr/0014-agents-raise-decision-cards.md). Infinitary's documentation and two product images were read on 2026-12-23; the layout in P4.6 follows them.

- **P4.5.1 `kiln decide`** (sonnet)
  - Files: `crates/core/src/cards.rs` (`Card`, `CardOption`, `CardStore`, `CardLog`), new `crates/core/src/decide.rs` (`Draft`, `validate`, `raise`), new `crates/cli/src/decide.rs`, `crates/cli/src/main.rs`, new `crates/cli/tests/decide.rs`, `docs/FORMATS.md` ("Cards"), `docs/CLI.md`.
  - `kiln decide --json-input <file|->` takes the whole card. The same with flags: `--question`, `--answer`, `--option "label|gives|gets|effect"` (2 or 3 times), `--recommend <n>`, `--urgent`, `--file <path[:line]>` (up to 5), `--diff`, `--image <path>`, `--replaces <card>`, `--json`. `kiln decide --check` validates only.
  - Limits: question at most 80 characters, ending in `?`. Answer one sentence of at most 25 words. Label at most 40 characters, `gives` and `gets` at most 12 words each, `effect` at most 25 words. Exactly one recommended. Every broken rule is reported at once, with exit code 2 and nothing written.
  - Text is made safe as review findings are (`deliver::clean`). Files and the image must exist inside the Session's repository or the Workspace; paths are stored, not contents. Image: PNG or JPEG, at most 5 MB.
  - The Session comes from `KILN_SESSION`; without it the command fails and says so. The same question open in the same Session returns the existing card. At most 3 open agent cards per Session.
  - Local format, still `"v":1`: an option gets optional `gives`, `gets`, `effect`, `recommended`; a card optional `answer`, `urgent`, `evidence` (`files`, `diff`, `image`); `meta.type` is `agent_decision`. `--replaces` resolves the old card as `replaced` and the new one takes its `created`, so it keeps its place.
  - Tests: every limit at and just over it, sentence and word counting, unsafe text, paths outside, duplicates, replacing, an old card log still read.
  - Done when: an agent can raise a card from bash and from PowerShell, and `kiln cards show --json` returns every field.
- **P4.5.2 Answers back to the agent** (sonnet)
  - Files: `crates/core/src/drift.rs` (`resolve_card`), `crates/core/src/cards.rs` (`Resolution`, `append_resolved`), `crates/core/src/review/deliver.rs` (`DeliveryStore::queue`, `compose`), `crates/core/src/primer.rs` (`build_primer`), `crates/cli/src/cards.rs` (`CardsCmd::Resolve`), `crates/app/src/terminal_area.rs` (`resolve_card_option`), `crates/core/tests/{deliveries,primer}.rs`, `docs/FORMATS.md` ("Cards", "Deliveries"), `docs/CLI.md`.
  - An answer is an option with an optional note, `other` with text, or `decline` with an optional note. `other` and `decline` are reserved keys that every open Decision card with `meta.type` `agent_decision` takes. Later is not an answer: a new record `card_put_aside` (`id`, `on`) keeps the card open.
  - `card_resolved` gets an optional `text`, at most 1,000 characters.
  - Queued before the card is resolved, as findings are. Text: `Answer to your question "<question>": <label>. <effect> Note: <note>`, or `none of the options: <text>`, or `declined; do not do any of the options`. In one paste, answers come first, then findings under their own heading.
  - All rules of `deliver::decide` stay as they are, so nothing is written at a permission prompt or to a shell.
  - `kiln cards resolve <card> <key> [--text "..."]`, `kiln cards put-aside <card> [--undo]`. An agent must not answer its own card: `resolve` of an `agent_decision` card is refused when `KILN_SESSION` is that card's Session.
  - Primer, at most 8 lines, in every Session: raise a card only when the user's choice changes what you do next and you can go on or stop cleanly meanwhile; if you cannot go on, use your own question prompt; never both; say what you decided yourself in your reply, not on a card; one example command.
  - Tests: each kind of answer end to end into a fake Session, a mixed paste, put aside and back, an ended Session, own card refused, Primer size.
  - Done when: an answer reaches a real Claude Session as one message (manual, listed in `MANUAL-CHECKS.md`).

### P4.6 Decision cards: the look
- **P4.6.1 Card layout and order** (sonnet)
  - Files: `crates/app/src/cards_model.rs` (`CardView`, `card_view`, `visible`, `primary_option`), `crates/app/src/cards_panel.rs` (`render_card`), `crates/core/src/drift.rs` (`drift_card`), `crates/core/src/review/cards.rs` (`finding_card`), their tests, `docs/UI.md`.
  - Top to bottom: Session number and Ticket, with age at the right; the question as title; the one-sentence answer; option rows; evidence, folded; the action area of P4.6.2. An option row has a radio mark, label, gives, gets and a "Recommended" tag. Nothing is chosen at first.
  - At 460 px a row is two lines: label and tag, then "Gives up ..." and "Gets ...". Colour marks only the tag and the chosen row.
  - Evidence folds out in place: files open in a File tab at their line, the diff opens the diff sidebar on that Session, the image is shown at panel width.
  - Order: open before put aside before resolved, Decisions before Info, urgent first, then oldest first. While a card has the focus or a text being typed, the list keeps its order and new cards go to the end.
  - Drift and finding cards use the same fields. Drift: "Is Session 3 now working on kiln-2?", with Switch recommended for a branch or command and Keep for a mention in a prompt, and New Ticket. Finding: "Fix this <severity> finding in <file>?", Fix it (recommended) or Dismiss, the detail folded. Their keys (`rebind`, `keep`, `discovered`, `accept`, `dismiss`) and `meta` do not change, so old cards, duplicate checks and scripts keep working. Cards already in the log keep their old text and are drawn from `body_md`.
  - Result and Script cards keep their content.
  - Tests: view model per card type, an old card, order, a frozen order while typing.
  - Done when: every open Decision card reads in this order, and an old log renders without loss.
- **P4.6.2 Answering and proof** (sonnet, after P4.6.1)
  - Files: `crates/app/src/cards_panel.rs` (`CardCmd`, `CardsPanel::handle`, `bind_keys`), `crates/app/src/cards_model.rs`, `crates/app/src/ticker_model.rs` (`open_counts` users), new `crates/app/src/e2e/cards.rs`, `crates/app/src/e2e/shots.rs`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - Below the evidence: a text box ("Add a note, or say something else"), a line saying what the chosen option does, then the buttons: the chosen option (primary), Something else, Later, Decline. Something else is on once there is text. Decline sits apart from the primary button.
  - Choosing a row sends nothing; the button sends. With the card focused and the text box not, `1` to `3` choose, Enter sends the choice, `L` puts aside and Esc goes back. In the text box Ctrl+Enter (Cmd+Enter) sends: the chosen option with the text as a note, or something else when none is chosen.
  - The text survives closing the panel, until the card is answered. It is not saved to disk.
  - After an answer the card pulses, folds to question and answer given, and shows its delivery state with Send now and Cancel send as today. Put-aside cards sit under a folded "Put aside (n)" and leave the status bar's count.
  - Drift, finding, Script and result cards have no Something else, as nobody would read it.
  - Tests: keys, both ways to send, text kept, counts, delivery state. e2e for one whole answer. Screenshots of an agent card, a finding and a resolved card, in both themes, into `docs/screenshots/`.
  - Done when: CI is green and the screenshots are ready for the user to look at.

## Phases 21 to 26: the next round
What was asked: [next-round.md](next-round.md). Open questions were decided by the planning agent on 2026-12-23, on the user's delegation. Not started. Its items are spread over more phases, so that each has two sub-phases of half a context:

| next-round.md | Here |
| --- | --- |
| 21.1 Proof of checks | Phase 21 |
| 21.2 Warnings | Phase 22 |
| 22.1 Live Session card | Phase 23 |
| 22.2 Restore Sessions | Phase 24, [ADR-0017](adr/0017-restore-last-sessions.md) |
| 22.1 No comments in code (the switch) | Phase 25 |
| 22.3 Clean out Kiln's comments | Phase 26, **blocked** |
| P2.5 Keep agents running | decided in [ADR-0016](adr/0016-closing-the-window-keeps-sessions.md), built in Phase 32 |

| Step | Sub-phases, in parallel | Needs |
| --- | --- | --- |
| 1 | 21.1, 25.1 | Part 4 in the base branch |
| 2 | 21.2, 22.1, 24.1, 25.2 | step 1 |
| 3 | 22.2, 23.1, 24.2 | step 2 |
| 4 | 23.2 | step 3 |
| 5 | 26.1, then 26.2 | blocked, see Phase 26 |

Sub-phases of one step share no source file, except one-line `mod` additions in `crates/core/src/lib.rs`, `crates/app/src/main.rs` and `crates/app/src/e2e.rs`. They may touch different sections of `docs/FORMATS.md`, `docs/CLI.md`, `docs/UI.md`, `docs/USER_GUIDE.md` and `MANUAL-CHECKS.md`. Merge one at a time. Every sub-phase ends with build, nextest, clippy and fmt green, its docs updated and a local commit. New screenshots come from CI. New code carries no ordinary comments (Phase 25's rule), only doc comments.

Seen in 20 local event logs on 2026-12-23 (field names only), and true for all of this:

- Claude Code on Windows also uses a `PowerShell` tool, with the same input as `Bash`. `activity.rs` ignores it today.
- `tool_response` of both has `stdout`, `stderr` and `interrupted`. Large output adds `persistedOutputPath`. A background command returns at once, with `backgroundTaskId` and `backgroundOutputPath`; long commands are moved there too (`timedOutAfterMs`).
- `description` is missing on about three of four `Bash` calls. `Stop` has `last_assistant_message` and `background_tasks`.
- A log can reach 27 MB, so each log is read once, from an offset, for everything new here.

### Phase 21: Proof of checks
- **21.1 Check runs in core** (sonnet)
  - Files: `crates/core/src/events.rs` (`HookKind`, `parse_hook`), `crates/core/src/session/launch.rs` (`AGENT_HOOK_EVENTS`, `agent_settings_json`), `crates/core/src/attention.rs` (`AttentionTracker::push`), `crates/core/src/activity.rs` (`step_of`, `ActivityTracker::push`), `crates/core/src/workspace.rs` (`WorkspaceConfig`), new `crates/core/src/shellcmd.rs`, `checks.rs`, `digest.rs`, `crates/cli/src/sessions.rs` (`SessionCmd`), `crates/hook/tests/{spool,real_claude}.rs`, `docs/FORMATS.md` ("Event log", "Agent settings file", "File activity", ".kiln/config.toml"), `docs/CLI.md`.
  - Hook events: register `PostToolUseFailure` and `PermissionRequest`, both with matcher `*` (today's `ends_with("ToolUse")` misses them). New `HookKind::ToolFailed { tool, input, error, interrupted }` and `HookKind::PermissionAsk { tool, input }`. `kiln-hook` prints nothing for either, so Claude Code's own prompt is unchanged; check that in the real-Claude test.
  - `ToolFailed` ends an open call in `attention.rs` as `PostTool` does. `PermissionAsk` changes nothing there: the wait, its sound and delivery still follow `Notification`. Phase 23 uses it.
  - Activity: `PowerShell` becomes a `Command` like `Bash`.
  - `shellcmd.rs`: splits a command into parts with the operator between them (quotes, escapes, line continuations, `2>&1`, heredoc bodies skipped), and gives each part's words past `VAR=value`, `sudo`, `time`, `timeout N`, `nohup`, `rtk`, `rtk proxy`, `env`. It looks one level into `bash -c`, `sh -c`, `powershell -Command`, `pwsh -c` and `cmd /c`. `scripts.rs` and `drift.rs` keep their own splitters: changing them would change candidate keys.
  - Recognised, Workspace entries first ([ADR-0015](adr/0015-workspace-check-commands.md)):
    - test: `cargo test`, `cargo nextest run`, `npm|pnpm|yarn test` and `run test*`, `vitest`, `jest` (also through `npx`, `pnpm exec`), `pytest`, `python -m pytest`, `go test`, `dotnet test`
    - build: `cargo build`, `cargo check`, `npm|pnpm|yarn build` and `run build*`, `tsc`, `go build`, `dotnet build`
    - lint: `cargo clippy`, `cargo fmt` with `--check`, `eslint`, `ruff check`, `go vet`, `npm|pnpm|yarn run lint*`
    - `--help`, `--version`, `--list` and `--no-run` do not count as test runs.
  - `CheckRun { started, ended, duration, command, kind, scope, outcome, counts, changed_after, subagent }`. `Outcome` is `Pass`, `Fail`, `Running`, `Stopped` or `Unseen` (it ran, the result was not seen).
  - Pass or fail. The exit is the check's own only when nothing but `&&` follows it (`PostTool`), or when it is the only check in a command that failed (`ToolFailed`) and no pipe hides it.
    - `Fail`: any printed failure, or its own exit is a failure, whatever the counts say (a later crate that does not compile).
    - `Pass`: its own exit is a success; or the exit is not its own, printed counts have no failure, and the output has no error line of that tool.
    - `Unseen`: everything else. So `cargo test | tail` without counts is never a pass, and in a failed chain a check without counts of its own has no result.
  - Counts: cargo test (all `test result:` lines added up), nextest `Summary`, vitest, jest, pytest, dotnet test, and the shortened forms `rtk` prints. Take each format from a real run, kept as a small text fixture. Only printed numbers count; `go test` without `-v` has none. The total is passed plus failed; skipped is separate. A run of 0 tests is `Pass` with total 0, and is worded "0 tests ran".
  - Output comes from `tool_response` or `error`, else the last 64 KiB of `persistedOutputPath`. A background run is `Running`; its `backgroundOutputPath` is looked at again until counts appear, then it is done. Without counts it becomes `Unseen` once a later `Stop` no longer lists its task in `background_tasks`, or the Session ends. A missing file is `Unseen`. Read only paths named in that Session's own log.
  - Scope: `<repository folder>/<path argument>`; with `-p x` `<repository>: x`; with a name filter `<repository>: "<filter>"`; else `<repository>/*`. The folder comes from the hook's `cwd` and any `cd` before it in the same command.
  - Out of date: `changed_after` is the number of files the Session, sub-agents included, edited in that repository since the run *started*, or 1 at least when it ran `git checkout`, `switch`, `pull`, `merge`, `rebase`, `reset`, `restore` or `stash` since. The result stays.
  - `digest.rs`: `Digest { checks }`, `DigestTracker` (one read of the log, one offset, as `ActivityTracker::refresh`) and `DigestCache` for the Sessions that have not ended. `Pre` and `Post` are matched by `tool_use_id`, else by tool and input, as a hook of the user's may rewrite the command. Nothing is stored.
  - `kiln session checks <id> [--json]`: newest first, and which `[[checks]]` entries were skipped.
  - Tests: each tool's fixture for pass, fail and no counts; pipes, `|| true`, `;`, `&&` chains, heredocs that mention `cargo test`; background with and without counts; out of date by edit, sub-agent and checkout; a Workspace entry, a broken one; a failed call closes the open tool; old logs give the same activity as before.
  - Done when: a real failing and a real passing `cargo test` in a Session both show in `kiln session checks`, and no fixture gives a pass that the output does not support.
- **21.2 In the status bar, with a log** (sonnet)
  - Files: `crates/app/src/ticker.rs` (`Place`, `place_label`, `render_place`, `render_usage`), `crates/app/src/terminal_area.rs` (`TickerState::update`, `PollJob::run`, `PollResult`, `apply_poll`), new `crates/app/src/checks_panel.rs`, new `crates/app/src/e2e/checks.rs`, `docs/UI.md` ("Status"), `docs/USER_GUIDE.md`.
  - The 2 s poll refreshes the `DigestCache` off the UI thread; `TerminalArea::digests()` gives every Session's `Digest`. Later sub-phases add fields to `Digest` and need no change here.
  - One button at the left of the bar, after the Ticket and Working Doc buttons, for the focused Claude Session: the latest **test** run, `745/745 pass (kiln/*)`, `3/745 failed (kiln/*)`, or `tests pass`, `tests failed`, `tests running`, `tests ran, result not seen`. Without a test run, the latest build or lint: `build pass (kiln/*)`.
  - Without any run: `no test run seen`, muted, and only once the Session changed a file. Shells and Sessions that changed nothing show nothing. Never "untested".
  - Out of date: the same text, muted, with ` · 3 files changed since`. Colour is on the icon only (check, cross, clock), always with the word: green for a current pass, red for a fail, muted for the rest. The icon crossfades and the button pulses once when a run ends.
  - Narrow window: the scope goes first (before the reset times), then "files changed since"; the button itself goes after the usage figures and before the Ticket buttons.
  - A click grows the log out of the button, as `usage_panel.rs` does: newest first, at most 50 rows of time, command (one line, full in the tooltip), scope, result, duration. Without a duration the cell is empty. A sub-agent's run says so. Esc, a second click or a click outside closes it. It, the usage table and the card panel are never open together.
  - Tests: the label for each outcome, stale and narrow; rows; one panel at a time. e2e with the fake Claude: a run appears, an edit makes it out of date, the log opens and closes.
  - Done when: the result shows within 3 s of the run ending, and a 900 px window has no overlap.

### Phase 22: Warnings
- **22.1 Destructive commands and collisions in core** (sonnet)
  - Files: new `crates/core/src/warnings.rs`, `crates/core/src/digest.rs` (`Digest`, `DigestTracker`, `DigestCache`), `crates/cli/src/sessions.rs`, `docs/FORMATS.md` (new "Warnings", derived and not stored), `docs/CLI.md`.
  - Destructive, by the words from `shellcmd.rs`, main agent and sub-agents alike:
    - git, past `-C <dir>` and `-c`: `reset --hard`; `checkout` with `--`, `.`, `-f` or a path; `switch -f` and `--discard-changes`; `restore` unless only `--staged`; `clean` with `-f` and no `-n`; `stash` except `list` and `show`; `push` with `--force*`, `-f`, `--delete`, `--mirror` or a `+` refspec; `branch -d`, `-D` and `--delete`; `worktree remove --force`
    - files: `rm` with a recursive flag; `Remove-Item` and its aliases with `-Recurse`; `rd /s`, `del /s`; `find -delete`
    - databases: `DROP TABLE|DATABASE|SCHEMA` and `TRUNCATE` in the arguments or heredoc of `psql`, `mysql`, `sqlite3` or `sqlcmd`
  - Not a warning: file removal where every target is inside a build or cache folder (`target`, `node_modules`, `dist`, `build`, `.next`, `__pycache__`) or the system's temp folder.
  - `git checkout <word>` is a warning only when `<word>` is a file in the hook's `cwd`; else it is a branch.
  - `Warning { id, ts, session, subagent, kind, command, state }`. `state` is `Asked` (no result yet), `Ran`, `Failed`, or `NotRun` (the turn ended without a result: denied). `NotRun` ones are left out of the list. The ID comes from the Session and the line's offset, so it is stable.
  - Collisions, only between Sessions that have not ended:
    - Same file: Session A edits a file that B edited earlier, and no commit holding that path is newer than B's edit (`git log -1 --format=%ct -- <path>`). One warning per pair and file, on both.
    - Same checkout: A runs a destructive git command that changes the working tree, in a working tree B works in (B's hook folders, `folders::hook_folders`). One per command, on both. A linked worktree is its own working tree.
    - Git is asked only once a pair is found, off the UI thread, 2 s limit; with no answer there is no warning.
  - `Digest` gets `warnings`, and `touched`: each edited file with the other live Sessions that edited it.
  - The words say it may have happened already: "Ran `git reset --hard`", "Asked to run ...", "Session 2 also changed src/a.rs and has not committed it". Core gives Session IDs; the app puts in the numbers, the CLI short IDs.
  - `kiln session warnings <id> [--json]`.
  - Tests: a table of commands that must and must not match (quotes, a commit message naming `git reset --hard`, `--dry-run`, wrappers, PowerShell); denied, failed and allowed; collisions with a commit in between, with an ended Session, across two worktrees, and three Sessions on one file.
  - Done when: the table passes and the digest of a 27 MB log takes no longer than its `ActivityTracker` read plus 20%.
- **22.2 Showing them** (sonnet)
  - Files: `crates/app/src/activity_feed.rs` (`ActivityFeed`, `render`), `crates/app/src/session_bar.rs` (`Entry`, `entries`, `render_entry`), `crates/app/src/diff_sidebar.rs` (`render_row`), `crates/app/src/diff_poll.rs`, new `crates/app/src/e2e/warnings.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - Activity feed: warnings of the focused Session are pinned above the steps, amber with a triangle icon, newest first, at most three and then "+n". Each has a "Seen" button of 28 px. While one is unseen the feed neither hides nor fades. The step itself stays in the list, marked.
  - Seen is kept in memory, per warning ID. After a restart only warnings from the last hour start unseen.
  - Session bar: an entry with unseen warnings has a small amber triangle; the tooltip says how many. It is separate from the red idle ring. A click goes to the terminal as today.
  - Diff sidebar: a file another live Session also edited says "also Session 2" in muted text, from `Digest::touched`. The diff itself is not split.
  - No sound, no notification and no card in the card log. Nothing blocks a command.
  - User guide: a warning can come after the command ran; edits made by shell commands are not seen; git aliases and scripts are not looked into.
  - Tests: pinned order and "+n", seen, no fade, bar mark, sidebar text. e2e with two fake Sessions on one file: both show it, each naming the other's number.
  - Done when: a destructive command in a Session that is not in front is visible without opening it.

### Phase 23: Live Session card
P2.1 (usage per Ticket) adds to this card later; build this first.

- **23.1 What the card says, in core** (sonnet)
  - Files: new `crates/core/src/live.rs`, `crates/core/src/digest.rs`, `crates/cli/src/sessions.rs`, `docs/FORMATS.md` (new "Session card", derived and not stored), `docs/CLI.md`.
  - `LiveCard`, with each part left out when it is not known:
    - `asked`: the last main-agent `UserPromptSubmit`, at most 400 characters. Prompts Claude Code sends itself (the text is one `<...>` block) are skipped.
    - `why`: the last three texts Claude wrote since that prompt, from the transcript. Text blocks only, never thinking, tool results or sub-agent lines. At most 600 characters each, cut at a word with `…`, otherwise as written.
    - `doing`: the open tool call: its `description`, else `attention::tool_label`; sub-agents as "and n in sub-agents".
    - `plan`: from `TodoWrite`, or `TaskCreate` and `TaskUpdate`: text and state per item. None of the local logs had these, so take the field names from a real run.
    - `permission`: tool and the whole command or path of the last `PermissionAsk`, shown until a later event of that agent. Never shortened; the app scrolls it.
    - `changed`: files with added and removed lines (`git::report::session_diff`) and "also Session n" (`Digest::touched`).
    - `checks` (latest per kind) and `warnings`.
    - `finished`: `last_assistant_message` of `Stop`. It takes the place of `why` and `doing` until the next prompt.
    - `state`, start, end, Ticket, and `resumed_from` when the log has it.
  - The transcript is read as `usage.rs` reads it: by offset, whole lines only, the first time from the last `result::TRANSCRIPT_TAIL` bytes. A line that does not parse is skipped. The path comes from the log.
  - `changed` runs git, so it is asked for apart from the rest: only for a card on screen, at most every 5 s, one at a time. An ended Session's is read once.
  - No model call: `live.rs` starts no process but git, and does not use `catchup::summary`. A test sets `summary_command` to a program that leaves a file and checks that it never ran.
  - `kiln session card <id> [--json]`.
  - Tests: each part from fixtures; missing and broken transcript; a prompt after a finish; a permission asked, answered and denied; an ended Session; limits on multi-byte text.
  - Done when: the card of a real Session matches what its terminal shows, checked by hand once.
- **23.2 The card in the panel** (sonnet)
  - Files: `crates/app/src/cards_model.rs` (`PanelTarget`), `crates/app/src/cards_panel.rs` (`CardsPanel::{switch, render_tabs}`, `CardCmd`, `render`), new `crates/app/src/live_card.rs`, `crates/app/src/session_bar.rs` (`render_entry`), `crates/app/src/ticker.rs` (`Place`), `crates/app/src/terminal_area.rs`, new `crates/app/src/e2e/live_card.rs`, `crates/app/src/e2e/shots.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`, `GLOSSARY.md` ("Session card").
  - A new view **Sessions** in the card panel, `PanelTarget::Sessions`: one card per agent Session, running ones first by number, then those that ended in the last 24 hours. One is open at a time; the others show number, Ticket, state and one line (permission, else doing, else finished).
  - Order in an open card: number, Ticket and state; the permission asked, when there is one; warnings; asked; why and doing, or finished; plan; changed files; checks. Permission leads because it is what waits for the user. It is shown to be read; the answer is given in the terminal, one click away ("Go to terminal").
  - Text is plain, except `finished`, which is Markdown as on result cards. Files open their diff tab, checks open nothing. Changed files and plan fold after five rows.
  - Two ways in: a card button on a Claude Session's entry in the Session bar (28 px, quiet, always there), and a "Session" button in the status bar for the focused Claude Session. Both open the panel on that Session, from the element pressed; a second press closes it. A shell, and Claude typed by hand into a shell, have no log and so no button.
  - It updates in place while open, at the poll's pace. New text is revealed with a mask and does not move what is being read: the list holds its order while a card has the focus. Closed, it costs nothing beyond the poll.
  - Result cards stay as they are and get "Show Session", which opens this view on that Session. The live card itself is not in the card log and not in any count.
  - Tests: list order, one open, header line, held order, both buttons, a shell has none. e2e with the fake Claude: asked, why, permission, finished. Screenshots of a working, a waiting and a finished card in both themes.
  - Done when: with three Sessions working, each one's card says what it does and what it needs without opening its terminal, and CI is green.

### Phase 24: Restore last Sessions
Rules: [ADR-0017](adr/0017-restore-last-sessions.md). Independent of [ADR-0016](adr/0016-closing-the-window-keeps-sessions.md).

- **24.1 The record and the plan, in core** (sonnet)
  - Files: new `crates/core/src/restore.rs`, `crates/core/src/dirs.rs`, `crates/core/src/session/launch.rs` (`StartOptions`, `prepare_session_opts`), `crates/core/src/events.rs` (`KilnEvent::SessionStarted`, `parse_kiln`, `kiln_line`), `crates/core/src/usage.rs` (`UsageStore::{refresh_all, refresh_file}`), `crates/core/tests/sessions.rs`, `docs/FORMATS.md` (new "Restore file", "Event log").
  - `restore.json`, `"version": 1`, atomic: `pid`, `saved_at`, and `windows`: each `main` or detached, with a tree of splits (`axis`, `ratio`) and panes (`tabs`, `active`). A tab is `{ "kind": "claude"|"shell", "cwd", "session", "binding" }`. Document, diff and File tabs stay in `ui.json`. No titles, commands or terminal text.
  - At start, a file whose `pid` is not a living Kiln process and that has a terminal in it moves to `restore-last.json`, replacing the one there. That one is the offer. It stays until it is used, dismissed, or replaced by a later run that had terminals. A second Kiln process neither writes nor offers while the first lives.
  - `Offer`: per item the kind, folder, Ticket, conversation, age, tokens and cache state, or why it cannot come back: folder gone, transcript gone, already open, agent is not Claude.
  - The conversation is the last main-agent `session_id` in the Session's log, since `/clear` changes it; `SessionRecord::agent_session` follows it too. It must be ASCII letters, digits and `-`, as it goes onto a command line.
  - Tokens: `Tokens::input_all()` plus output of the transcript's last usage line. Cache: `idle::cache_minutes_left` on the statusline snapshot; without one, "expired" after an hour and "unknown" before.
  - `plan(offer, chosen)`: the ordered steps to rebuild the tree from the chosen items only: `First`, `SplitOf { item, axis, ratio, before }`, `TabOf { item }`. Panes with nothing chosen vanish. Pure.
  - `StartOptions::resume: Option<String>` adds `--resume <id>` for Claude; `--settings` and `--mcp-config` are passed as always, as Claude Code does not restore them. `resumed_from` goes into `session_started`. The Primer is written as for any Session.
  - Usage: when two Sessions name one transcript it belongs to the newest Session ID, whatever order the map gives. Today it would flip at each poll.
  - Tests: round trip, unknown version, broken file, living and dead `pid`, two processes, `/clear` in the log, each reason, plans for nested splits with items left out, the command line per shell (`session/typed.rs`), a shared transcript counted once and steadily.
  - Done when: a saved tree of three windows gives the same tree back through `plan`.
- **24.2 The offer** (sonnet)
  - Files: `crates/app/src/terminal_area.rs` (`new`, `after_change`, `launch_session`, `open_session_tab`, `spawn_terminal`), `crates/app/src/app.rs`, new `crates/app/src/restore_bar.rs`, new `crates/app/src/e2e/restore.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - Saving: after a layout change and when a shell's folder changes (`Header::folder`), at most once a second, off the UI thread, and at quit before `service.close_all()`.
  - At start, when there is an offer: one line above the panes, revealed with a mask: "Last time: 3 Claude conversations, 2 shells", what it costs ("the next message in each re-reads about 410k tokens in all; the cache has expired"), then **Restore last Sessions**, "Choose…" and a close button. The button restores everything that can come back.
  - "Choose…" grows the list out of the line: a check box per item with kind, folder, Ticket, age and tokens; shells say "new shell in this folder"; items that cannot come back are off, with the reason.
  - It stays while the user opens other terminals, and goes when used or closed. Closing it drops the offer for good; the tooltip says so.
  - Restoring runs the steps one after another, off the UI thread, with "Restoring 2 of 5". Windows and splits come back when the main window has no terminal yet; else everything opens as tabs in the focused pane. A step that fails is named in the notice and the rest go on, into the focused pane when their place is missing.
  - Numbers are new, given in the saved order. The usual Claude start applies (typed into a shell), so the shell stays when Claude exits.
  - Claude Code may ask "Resume this conversation?" itself. Kiln types nothing into it. Check that deliveries are not sent while it is open, as `SessionStart` counts as idle in `attention.rs`; if one can be, hold deliveries of a resumed Session until its first prompt.
  - Comments and docs that say terminals are never restored are brought up to date (`TerminalArea::new`, `ui_state::is_remembered` stays as it is).
  - Tests: the line's text, reasons, the list, dismissing. e2e: two splits with a shell and a fake Claude, restart, restore, same splits and folders, `--resume` with the right ID; nothing opens without a click.
  - Done when: that passes on all three systems, and a real conversation comes back by hand on the dev PC (`MANUAL-CHECKS.md`, also after a kill of the process).

### Phase 25: No comments in code, per repository
- **25.1 The setting and the Primer** (haiku)
  - Files: `crates/core/src/settings.rs` (`Settings`), `crates/core/src/validate.rs` (`validate_settings`), `crates/core/src/primer.rs` (`build_with`, `primer_with`), `crates/core/tests/primer.rs`, `docs/FORMATS.md` ("settings.toml", "Primer file").
  - Stored in Kiln's `settings.toml`: `no_comment_repos`, a list of absolute folders, empty by default. Not a file in the repository: that would put Kiln's files into other people's code. So no ADR. A repository that wants the rule for everybody says so in its own `CLAUDE.md`.
  - An entry is the main checkout (`RepoInfo::main_checkout`); linked worktrees of it are covered. At most 10; more is a validation error. A folder that is gone is not an error, and is left out of the Primer.
  - The Primer gets a section only when an entry exists, whatever folder the Session starts in, as a Session can move between repositories. `primer_with` reads the setting through `Settings::load_from(dirs)`, as `result.rs` does, so `launch.rs` does not change. Text:

    ```
    ## Code comments
    In these repositories and their worktrees, write no code comments; say why in your reply, which Kiln shows on the Session's card: <paths>.
    Still allowed: doc comments, licence headers, `SAFETY:` notes, reasons on lint exceptions, and lines a tool reads. Leave existing comments alone unless asked.
    ```
  - It counts towards `PRIMER_CAP`: its length comes off the cap as `ASKING`'s does, so the Ticket's body shrinks first.
  - Tests: no entry gives a byte-identical Primer to before; one and ten entries; a missing folder; over the cap; the setting round trip.
  - Done when: `kiln settings show` lists it and the Primer names the repositories.
- **25.2 In Settings** (sonnet)
  - Files: `crates/app/src/settings_view.rs` (`SettingsView`, `save`, `render`; pattern: `add_row`, `remove_row`, `change_workspace`), `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - A section "No code comments": the list of repositories, each with Remove, and "Add repository…", which opens the system's folder dialog. A folder inside a repository or a worktree is stored as its main checkout; one outside git is refused with the reason at the row. The git call runs off the UI thread.
  - One line under it: "Agents are told not to write code comments there. Nothing is removed from existing code. Applies to Sessions started from now on."
  - Turning it on for the Kiln repository is the user's own setting, so it goes into `MANUAL-CHECKS.md` as one step and not into source.
  - Tests: add, duplicate, worktree, outside git, remove, save.
  - Done when: adding a repository and starting a Session puts the rule in its Primer.

### Phase 26: Clean the comments out of Kiln's code
**Blocked** until no other branch or worktree with unmerged work is open: it touches nearly every file. On 2026-12-23 many are open and nothing merges without the user's approval. Whoever starts it checks `git branch -a --no-merged main` and `git worktree list`, and the coordinator confirms. 26.2 starts after 26.1.

Rules for both: no behaviour change; one commit per crate, build, nextest, clippy, fmt and doctests after each.

- Goes: ordinary `//` and `/* */` comments, also trailing ones, tests included.
- Stays: `///`, `//!`, `// SAFETY:`, reasons beside `#[allow]`, licence headers, anything a tool reads, and text inside strings.
- A comment that gives a reason someone could undo by mistake (an OS bug, a race, a format quirk, an order that matters) is first moved: to a test name, the item's doc comment, an ADR or `docs/`. In doubt, move it. The commit body lists what was moved where.
- `vendor/` and `spike/` are left alone. TOML, YAML and scripts are not in scope.
- Proof: the token stream without ordinary comments is the same before and after, except doc comments that were added. Check with a throwaway script in the scratch folder, not with a new dependency.

- **26.1 `core`, `cli`, `hook`** (sonnet): about 540 comment lines (481, 39, 22) on 2026-12-23, plus about 20 trailing ones.
- **26.2 `app`, and the rule** (sonnet): about 405 lines. Then `CLAUDE.md` gets the rule under "Workflow", in the words of 25.1.
- Done when: `grep -rnE '^\s*//([^/!]|$)' crates --include='*.rs'` lists only what stays, and CI is green on all three systems.

## Phases 27 to 43: Parts 2 and 3 of the next round
What was asked: [next-round.md, Part 2](next-round.md#part-2-usage-per-ticket-and-search-asked-by-the-user-2026-12-22) and [Part 3](next-round.md#part-3-fixes-and-more-features-asked-by-the-user-2026-12-22). Open questions were decided by the planning agent on 2026-12-23, on the user's delegation. Not started. Fixes come first, then features by value to the user.

| Item | Here | Already there |
| --- | --- | --- |
| P3.2 no notifications on Kiln, P3.10 mute, P3.15 usage warning | Phase 27 | |
| P3.1 activity log, P3.3 who is waiting | Phase 28 | warnings pinned until seen (22.2) |
| P3.11 exact copy and paste | Phase 29 | the keys (20.1) |
| P3.17 Markdown, P3.18 no pop-up, P3.19 live reload | Phase 30 | File tabs (18.1), a Preview button, a poll of the file that asks before losing edits |
| P2.3 keep awake, P3.22 confirm closing | Phase 31 | |
| P2.5 keep agents running | Phase 32, [ADR-0016](adr/0016-closing-the-window-keeps-sessions.md) | restore (Phase 24) |
| P2.1 usage per Ticket | Phase 33, [ADR-0018](adr/0018-usage-records-in-the-workspace.md) | usage per Session and model for 7 days (P4.3) |
| P3.14 context meter, P3.16 timer | Phase 34 | context of the focused Session in the status bar |
| P2.2 search past Sessions | Phase 35 | |
| P2.4 paste a screenshot, P3.8 drag a file in | Phase 36 | Claude Code's own image paste |
| P3.9 text size, P3.7 find | Phase 37 | |
| P3.12 running processes | Phase 38 | the process table (17.1) |
| P3.21 maximise, P3.23 side-by-side diff | Phase 39 | |
| P3.5 Ticket timeline | Phase 40 | |
| P3.20 images, then diagrams | Phase 41 | |
| P3.13 before and after screenshots | Phase 42 | the Session browser (12.2) |
| P3.6 WSL Sessions | Phase 43, **blocked** | |
| P3.4, unpushed marker, hand off | not built: dropped, or not decided by the user | |

| Step | Sub-phases, in parallel | Needs |
| --- | --- | --- |
| 1 | 27.1, 28.1, 28.2, 29.1 | 23.2 merged into the base branch |
| 2 | 27.2, 29.2, 33.1, 34.1 | step 1 |
| 3 | 30.1, 32.1, 34.2, 39.2 | step 2 |
| 4 | 30.2, 31.1, 35.1, 38.1 | step 3 |
| 5 | 31.2, 36.1, 40.1, 41.1 | step 4 |
| 6 | 32.2, 36.2, 41.2, 42.1 | step 5 |
| 7 | 33.2, 37.1 | step 6 |
| 8 | 35.2, 40.2 | step 7 |
| 9 to 12 | 37.2, then 38.2, then 39.1, then 42.2 | one after another: all change `terminal_area.rs` |
| 13 | 43.1, then 43.2 | blocked, see Phase 43 |

Rules for all of them:

- Sub-phases of one step share no source file, except one-line `mod` additions (`crates/core/src/lib.rs`, `crates/core/src/{terminal,cdp}/mod.rs`, `crates/app/src/main.rs`, `crates/app/src/e2e.rs`) and new icons in `crates/app/src/assets.rs`. They may touch different sections of the docs, `GLOSSARY.md` and `MANUAL-CHECKS.md`. Merge one at a time.
- "Files" is the list the parallel groups rest on. A builder that needs another source file says so before touching it.
- Every sub-phase ends with build, nextest, clippy and fmt green, its docs updated and a local commit. New tests of the window go into the sub-phase's own `crates/app/src/e2e/` file, screenshots too; their baselines come from CI.
- New code carries no ordinary comments, only doc comments. A new `settings.toml` key is optional, has a default, and is documented in `docs/FORMATS.md`.
- Phase 26 stays blocked and touches nearly every file: run it after these phases or between two steps, never beside one.

### Phase 27: Quiet while you are here
- **27.1 No notification on Kiln, and a mute button** (sonnet)
  - Files: `crates/core/src/settings.rs` (`Settings`), `crates/app/src/notifications.rs` (`looking_at`, `signal`, `decision_signals`, `send_notice`), `crates/app/src/sound.rs` (`Sound::enabled`), `crates/app/src/app.rs` (title bar, `settings_saved`), `crates/app/src/assets.rs`, `crates/app/src/e2e/notify.rs`, `docs/UI.md` ("Title bar"), `docs/USER_GUIDE.md`.
  - While any Kiln window has the keyboard (`Notifications::active` is set) no desktop notification is sent, whichever Session it is about, the idle alert included. The check stands in `send_notice`, so nothing can go around it, and `signal` passes the same answer to `Gate::attention` as `looking`, so the gate does not record a notification that was never shown. What was held back is not sent later: the marks of 28.2 show it.
  - Sounds are not held back by focus. They are what tells the user while they are in another Session.
  - Mute: `muted` in `settings.toml`, `false` by default, kept over a restart. Muted means no sound and no desktop notification. The marks, cards and warnings stay.
  - The button is a bell beside Settings at the far end of the title bar, icon only, 28 px, tooltip "Mute sounds and notifications" or "Unmute". The icon crossfades to a struck-through bell. One click, no menu, no times.
  - It saves at once, through the write queue: load the file, change the one key, save, so an open Settings page or the CLI loses nothing. `SettingsView::save` starts from its own copy: `AppView` puts the current `muted` back into what it saves.
  - Tests: active window and other Session, no active window, detached window active; muted against each sound and reason; the key's round trip; Settings saved while muted. e2e: the recording notifier gets nothing while active, one after focus is lost, none while muted.
  - Done when: no path reaches `Desktop::show` while a window is active or Kiln is muted.
- **27.2 Warning at 80% of the 5-hour limit** (sonnet)
  - Files: new `crates/core/src/limit_alert.rs`, `crates/app/src/notifier.rs` (`Notice`, `show_now` on each system), `crates/app/src/notifications.rs`, `crates/app/src/terminal_area.rs` (`apply_poll`), `crates/app/src/e2e/notify.rs`, `docs/USER_GUIDE.md`.
  - `LimitAlert::check(&Limits, now) -> Option<u32>`, pure: due once when `five_hour.used_percentage` reaches 80, and again only for another `resets_at`. A reading whose reset has passed counts for nothing. Without `resets_at` it is due again once the reading fell under 80. The first reading after start counts too: at 85% the user is told.
  - 80 is fixed. No setting: the user named the number. Nothing for 7 days or spend; their meters already change colour.
  - Text: "82% of the 5-hour limit used", then "Resets in 1 h 20 min". On Kiln it is the notice line (`set_notice`), away from it a desktop notification under the rules of 27.1. No sound of its own.
  - `Notice::terminal` becomes `Option<TerminalId>`; a click on one without a terminal brings the main window to the front.
  - Tests: under, at and over 80; twice in one window; a new window; missing reset; muted; active or not. e2e with a written statusline snapshot.
  - Done when: a snapshot at 81% gives exactly one warning until the window resets.

### Phase 28: The activity log goes, and who is waiting shows
- **28.1 The activity log is opened, not always there** (sonnet)
  - Files: `crates/app/src/activity_feed.rs` (`ActivityFeed`, `apply`, `render`, `IDLE_AFTER`), `crates/app/src/ticker.rs` (`Place`, `place_label`, `render_place`), `crates/app/src/smoke/ticker.rs`, `crates/app/src/e2e/{shots,warnings}.rs`, `docs/UI.md` ("Warnings", "Status"), `docs/USER_GUIDE.md`.
  - New steps no longer bring the log up. In a long turn there is always a new step, so a log that only fades would still be there all the time.
  - It opens from an Activity button (the history icon, 28 px, tooltip) after the check button in the status bar, for a focused Claude Session with at least one step. The log grows where it is today and shows up to 30 steps.
  - It goes away by itself 8 s after the last step or the last time the pointer was over it, whichever is later; also with Esc, a second press, or when another terminal gets the focus. It leaves with a mask, not at 35% opacity.
  - Unseen warnings are the exception, as decided in Phase 22: they come up by themselves, alone without the steps, and stay until "Seen". This answers the open question under P3.1. No red count in the status bar: the Session bar already has the triangle.
  - The button drops out of a narrow bar just before the check button.
  - Tests: closed at first and after new steps; opens, closes by time, by Esc and by focus; the pointer keeps it; a warning alone. The smoke scenario opens it before it waits for `activity-feed`.
  - Done when: a Session at work for a minute shows nothing over its terminal unless asked or warned.
- **28.2 Who is waiting** (sonnet)
  - Files: new `crates/app/src/waiting.rs` (an `impl TerminalArea`, as `idle_alert.rs` is), `crates/app/src/idle_alert.rs` (reading `Entry::signal`), `crates/app/src/session_bar.rs` (`Entry`, `entries`, `render_entry`), `crates/app/src/terminal_window.rs` (`render_pane`), `crates/app/src/tokens.rs`, new `crates/app/src/e2e/waiting.rs`, `docs/UI.md` ("Terminals"), `docs/USER_GUIDE.md`.
  - `waiting_for(id) -> Option<WaitingFor>` with `Permission`, `Answer` or `Decision`: the last status signal of a terminal that reports its status, else `SessionAttention::waiting`, else an open Decision card of that Session that is not put aside. A finished turn is not waiting: the idle alert covers it, and marking it would mark nearly every Session.
  - Session bar entry: a steady hand icon in a new `tokens::waiting` colour (blue, apart from the muted idle clock and the amber triangle), and the words in the tooltip and the accessible name: "needs permission", "has a question", "has a decision for you". It does not blink.
  - Pane: a border in the same colour and a small tag with the same words at the top right, over the terminal, which takes no input. Not in the folder line, which the user keeps to folder and branch, and no new line, so the terminal does not resize. The tag is not dimmed with an unfocused pane.
  - Both go once the user answered. With the idle alert up as well, the ring wins on the entry and the icon stays.
  - Tests: each source and which one wins, a finished turn, a put-aside card, a shell. e2e with the fake Claude: permission asked, entry and pane marked, answered, gone; screenshots in both themes.
  - Done when: with three Sessions side by side, the one that waits can be named without reading a terminal.

### Phase 29: Exact copy and paste
The cause is not known. Both start from a failing test and end with a written finding, also when the cause lies outside Kiln.

- **29.1 Copy** (sonnet)
  - Files: `crates/core/src/terminal/select.rs` (`selection_text`), `crates/core/src/terminal/model.rs` (`feed_at`, `resize`), `crates/app/src/terminal_view.rs` (`press_selection`, `drag_selection`, `on_mouse_up`, `copy`), `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - First suspect, from reading the code: `copy` reads the grid when the key is pressed, not what was selected. A program that repaints in between, as Claude Code does while it works, changes the letters under the highlight; `alacritty_terminal` drops a selection for some erases but not for plain overwriting. Show it with a test that selects, feeds an overwrite and copies.
  - Fix: the text is taken when the selection ends (mouse up, or each step of a drag) and that is what is copied. When the cells under a selection no longer hold that text, the highlight goes, the text stays held and a chip says it can still be copied; copy, typing, paste or a new click lets it go. (Changed on 2026-12-23 from "copying gives nothing", which made Ctrl+C interrupt the program.) Scrolling moves the selection and is not a change.
  - Then go through a table of texts, each fed, selected and compared to the exact letter: accents typed as one and as two characters, CJK, emoji with joiners and skin tones, a wide character at the line's end, box drawing, tabs, a line wrapped by the terminal (no line break in it), a real line break, trailing spaces, a selection that begins or ends on half of a wide character, across scrollback, after a resize, and on both sides of a Claude run (`run_screen.rs`).
  - Lines Claude Code breaks itself are real line breaks in the terminal. Kiln does not join them: a guess would damage code. Say so in the user guide.
  - Tests: the table, the overwrite, scrolling while selected.
  - Done when: every row passes on all three systems and the finding is in the commit body.
- **29.2 Paste** (sonnet)
  - Files: `crates/core/src/terminal/keys.rs` (`paste_bytes`), `crates/core/src/terminal/mod.rs` (`paste`, `write`), `crates/app/src/terminal_view.rs` (`paste`), `crates/app/src/e2e/clipboard.rs`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - Check by a real round trip through the pty, with a small child that puts the terminal in raw mode and writes the bytes it got to a file: the table of 29.1, 1 KB, 64 KB and 1 MB, with and without bracketed paste, on all three systems. On Windows this goes through the shipped ConPTY, where a character outside the basic plane or a chunk cut inside one is the first suspect.
  - Writing a large paste must not hold the UI thread: over 16 KB it goes to the terminal from a background thread, whole characters at a time, in order with later typing.
  - Control characters other than tab and line breaks are removed from a paste, since a stray escape reads as a key. Line breaks stay as they are now.
  - When the wrong letters come from the program and not from Kiln (the child gets the right bytes, Claude Code shows others), Kiln changes nothing; the case goes into `MANUAL-CHECKS.md` with the steps.
  - Tests: the round trips, order with typing, control characters, an end marker inside the text.
  - Done when: what the child reads is what was on the clipboard, except the removed characters.

### Phase 30: Files beside the terminal
- **30.1 A file opens in its own pane** (sonnet)
  - Files: `crates/app/src/terminal_area.rs` (`open_file`, `open_at`), `crates/core/src/layout.rs` and `crates/core/src/windows.rs` (find a pane), `crates/app/src/file_view.rs` (`render_header`, `ask_close`), new `crates/app/src/e2e/files.rs`, `docs/UI.md` ("Terminals"), `docs/USER_GUIDE.md`.
  - The "pop-up" is a File tab that takes the place of the terminal in the same pane. Files, whatever opened them (a path in a terminal, a card, Ctrl+P, the diff), now never cover a terminal.
  - Where: the tab that already shows the file; else the pane of this window that already shows File, diff or document tabs, the focused one first; else a new pane to the right of the focused one, half of it. When half would be under 480 px wide, below it instead.
  - The terminal stays in sight and keeps running. A second file joins the first as a tab, so there is one extra pane and not one per file.
  - A real close button (`x`, 28 px, tooltip "Close") at the right end of the file's header, through `ask_close` when there are unsaved edits. Closing the last tab closes the pane (as `Layout::close_tab` does now), and the focus returns to the terminal.
  - Moving it is there already: File tabs drag to any pane or window (15.1). Diff and document tabs keep opening as they do.
  - Tests: each place in order, narrow window, detached window, last tab closed. e2e: click a path, the terminal is still painted, close, focus is back.
  - Done when: opening a file never hides a terminal, and it can be left open, returned to and closed with its x.
- **30.2 Markdown formatted, always up to date** (sonnet)
  - Files: `crates/app/src/file_view.rs` (`apply`, `disk_changed`, `toggle_preview`, `render_header`), `crates/app/src/e2e/files.rs`, `docs/USER_GUIDE.md`.
  - `.md` files open formatted, with the renderer in use now (`markdown::render_doc`, shared with the Working Doc). The Preview button becomes a switch of two, **Formatted** and **Raw**, 28 px. Opened at a line (`goto`), a file starts in Raw. The choice holds for that tab.
  - Reload when the file changes on disk is there for the raw text; `apply` drops the preview, so a formatted file would jump to raw. It must stay in its mode, at its scroll position, and the cursor at its line, or at the last line when the file got shorter.
  - Unsaved edits are never overwritten: the "changed on disk" question of today stays, also when Formatted is showing them. Switching to Formatted shows the text with the edits.
  - A file that is written in pieces is read once its time and size held still for one poll.
  - Tests: mode, scroll and cursor over a reload; edits and a change on disk; a deleted file that comes back; opening at a line.
  - Done when: a file Claude is writing can be read formatted beside its terminal, without a jump and without a click.

### Phase 31: Closing safely, and staying awake
- **31.1 What counts as working, and keep the PC awake** (sonnet)
  - Files: new `crates/core/src/work.rs`, new `crates/app/src/awake.rs`, `crates/core/src/settings.rs`, `crates/app/src/settings_view.rs`, `crates/app/src/terminal_area.rs` (`apply_poll`), `crates/app/Cargo.toml` (`Win32_System_Power`), `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - `work.rs`, one definition for this phase and the next: `Work` is `Working` (a Claude for which `idle::is_working` is true), `AgentOpen` (Claude runs, but is idle or waits for the user), `Command` (a shell with a child process, from `ProcessTable::children`) or `Nothing`.
  - Awake while any terminal is `Working`. Not for `AgentOpen`, as the user asked, and not for `Command`: a dev server would keep the PC on all night.
  - The system stays awake, the screen may turn off. `keep_awake` in Settings, on by default: "Keep the computer awake while Claude works".
  - Windows: `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)` from one thread that lives as long as the app, with a `SAFETY:` note as in `sound.rs`. macOS: a `caffeinate -i -w <Kiln's pid>` child. Linux: a `systemd-inhibit --what=idle:sleep --who=Kiln --mode=block` child around a command that ends with Kiln. No new crate. Where the program is missing, one line on stderr and nothing else.
  - Let go 30 s after the last Session stopped working, so it does not flap between two turns, and at once on quit.
  - Tests: `Work` for each case; hold, delay and release with a fake holder and clock; the setting off; the child ends when Kiln is killed (Linux, macOS).
  - Done when: `powercfg /requests`, `pmset -g assertions` and `systemd-inhibit --list` each show Kiln only while a Session works (`MANUAL-CHECKS.md`).
- **31.2 Ask before closing what still works** (sonnet)
  - Files: new `crates/app/src/close_prompt.rs`, `crates/app/src/terminal_area.rs` (`close_tab`, `close_pane`, `confirm_quit`), `crates/app/src/terminal_window.rs` (`render_pane`), `crates/app/src/app.rs` (`confirm_quit`), new `crates/app/src/e2e/closing.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - Asked for `Working` and `Command`. An idle Claude or an empty shell closes at once, as now.
  - The question is a banner at the top of that terminal's pane, revealed with a mask, in the form of the unsaved-changes one: "Session 2 is still working. Close it?" or "`npm run dev` still runs here. Close it?", with **Keep it open** (primary, focused) and **Close** set apart. Esc keeps it. Closing by the bar's `x`, a middle click or the shortcut brings the tab to the front first.
  - A pane with several: one banner that names them. Unsaved edits are asked about first.
  - Closing the app with work running: the same banner in the main window, "2 Sessions are still working. Quit Kiln and end them?". The OS ending Kiln does not ask. Phase 32 changes what closing the window does; Quit keeps this question.
  - It goes by itself when the work ends, and then nothing is closed.
  - Tests: each kind of work and each way to close; the work ending meanwhile; several in a pane. e2e with the fake Claude.
  - Done when: no click or shortcut ends a working Session without a second one.

### Phase 32: Keep agents running
Rules: [ADR-0016](adr/0016-closing-the-window-keeps-sessions.md).

- **32.1 One Kiln per data folder** (sonnet)
  - Files: new `crates/core/src/instance.rs`, `crates/core/src/dirs.rs`, `crates/app/src/main.rs`, `crates/app/Cargo.toml` (Windows feature for `AllowSetForegroundWindow`), `docs/FORMATS.md` (new "Instance file").
  - The first process holds a lock on `<data>/instance.lock` and listens on `127.0.0.1` with a port the system picks. `<data>/instance.json`: `version`, `pid`, `port`, `token` (128 random bits), readable by the user only on Unix. The same on all three systems and from the standard library, unlike a named pipe.
  - A second start that finds the lock held sends `show <token>`, waits for `ok` and exits 0. The first brings its window to the front. Any other line, or a wrong token, closes the connection. The channel knows this one command.
  - No answer within 5 s: the second starts as today, so a hung Kiln never locks the user out. Restore already copes with two.
  - On Windows the second process first allows the first one to take the foreground, or its window would only flash.
  - Helper processes (webview, reviewer) and smoke runs do not take part.
  - Tests: lock and file, wrong token, broken file, a holder that died, no answer, two data folders side by side.
  - Done when: starting Kiln twice leaves one process, with its window in front, on all three systems.
- **32.2 Kiln without a window** (sonnet)
  - Files: `crates/app/src/main.rs`, `crates/app/src/app.rs` (`AppView::new`, `ensure_terminals`, `confirm_quit`), new `crates/app/src/background.rs`, `crates/app/src/terminal_area.rs`, new `crates/app/src/e2e/background.rs`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - Check first, before building on it: GPUI 0.3.0 goes on without a window under `QuitMode::Explicit` (`App::set_quit_mode`), timers and polls included, on Windows, macOS, X11 and Wayland. Where one does not, that system keeps the question of 31.2 when closing, and the report says so.
  - Closing the main window with any terminal that is not `Nothing` (31.1): windows close, detached ones included, and `Entity<TerminalArea>` lives on in a GPUI global. An open, idle Claude counts, as the ADR says "a running agent". With nothing running, closing quits as today. Unsaved edits are asked about first, and the window stays until they are answered.
  - `AppView::new` takes the living area when there is one, instead of making another. Windows, splits, numbers and scrollback are as they were; editors make themselves anew for the new window, as after a tab moved.
  - Coming back: a second start (32.1), a click on any Kiln notification, or the Dock icon on macOS (`App::on_reopen`).
  - On closing, one notification: "2 Sessions keep running. Start Kiln to see them." It is sent although Kiln had the focus, but not while muted.
  - Without a window the polls, usage, sounds, idle alert, notifications and keep-awake go on. Deliveries into a terminal go on too. Once every terminal is `Nothing`, Kiln saves and quits.
  - **Quit** ends everything and asks first (31.2): Cmd+Q on macOS, and "Quit Kiln" in the Settings page and as Ctrl+Shift+Alt+Q elsewhere, since closing no longer quits.
  - Tests: what closes and what stays, when it quits. e2e: close with the fake Claude working, open again, same terminal, number and scrollback, and output that came meanwhile.
  - Done when: that passes on all three systems, and by hand with a real Claude in mid-turn.

### Phase 33: Usage per Ticket
Rules: [ADR-0018](adr/0018-usage-records-in-the-workspace.md).

- **33.1 A lasting record per Session** (sonnet)
  - Files: new `crates/core/src/ticket_usage.rs`, `crates/core/src/usage.rs` (`parse_transcript_line`, sub-agent files), `crates/core/src/workspace.rs` (the path), `crates/cli/src/usage.rs`, `docs/FORMATS.md` ("Workspace layout", new "Usage record"), `docs/CLI.md` ("Usage"), `GLOSSARY.md`.
  - The total of a Session is counted from its whole transcripts, not from the 7 days of samples in `usage.json`, by offset and off the UI thread. Repeats of a message (same `key`) count once with their largest values, across sub-agent files too.
  - Whose tokens: a conversation resumed in another Session goes on in the same transcript, so a message belongs to the newest Session that names that transcript and had started by the time of the message. Nothing counts twice. `/clear` gives a Session a second transcript; both count.
  - A Session's tokens go to the Ticket it is bound to now, all of them. A rebind corrects the binding, so it moves the whole Session, as it does everywhere else.
  - The record is written when the Session ends, at quit, and at most every 5 minutes while it runs. At start, Sessions without one get it if their transcripts still exist, one at a time.
  - A record is never replaced by a smaller count when a transcript is gone or shorter: what was counted stays.
  - `ticket_total(id)`: `Tokens` with input, output, cache write and cache read apart, per model, the number of Sessions, and how many of them have no record. No cost and no share of a limit: neither can be measured per Ticket.
  - `kiln usage --ticket <id> [--json]` and `--session <id>`.
  - Tests: resume in the same and in another Ticket, `/clear`, sub-agents, repeats, rebind, transcript gone before and after a record, a broken record, an older Kiln's Workspace.
  - Done when: a Ticket's total equals the sum over its transcripts, checked once against a real one.
- **33.2 On the Ticket and the cards** (sonnet)
  - Files: `crates/app/src/terminal_area.rs` (`PollJob`, `apply_poll`), `crates/app/src/sidebar.rs` (`render_detail`), `crates/app/src/live_card.rs` (from 23.2), `crates/app/src/cards_panel.rs`, new `crates/app/src/e2e/ticket_usage.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - One quiet line: `1.2M tokens · 3 Sessions`, in the Ticket detail, on the Session card (the Session's own, then its Ticket's) and in the header of a Ticket's cards. A Session card without a Ticket shows its own only.
  - A click grows it in place into input, output, cache write and cache read, then per model. No colours and no meters: there is no limit to measure against.
  - Missing data is said: `1.2M tokens · 2 of 5 Sessions not recorded`, and `not recorded` when there is none. Never 0 for unknown.
  - Read by the poll, off the UI thread, only for what is on screen.
  - Tests: the line for each case, open and closed. e2e: a running Session's count goes up on its card and its Ticket.
  - Done when: the same number shows in all three places and in `kiln usage --ticket`.

### Phase 34: Each Session's context and time
- **34.1 In core** (haiku)
  - Files: new `crates/core/src/clock.rs`, `crates/core/src/attention.rs` (`SessionAttention`, `AttentionTracker::push`), `crates/core/src/live.rs` (`LiveCard`), `crates/cli/src/sessions.rs`, `docs/FORMATS.md` ("Session card"), `docs/CLI.md`.
  - `Clock { phase, since }`. `Working` since the last prompt, or since the last wait ended when that is later; `Waiting` since `Waiting::since`; `Done` since the turn ended, for which `SessionAttention` gets `idle_since`. A Session without a prompt yet has no clock.
  - `clock::text(clock, now)`: "working 12 min", "waiting 3 min", "done 2 h ago"; "just now" under a minute; never seconds, so it does not flicker.
  - Context: `SessionStatus::context_percentage`, as Claude Code reports it. Not reported means left out, never guessed from tokens.
  - `LiveCard` gets both, and `kiln session card --json` prints them.
  - Tests: each change of phase, a permission in mid-turn, sub-agents still running after `Stop`, clocks that go backwards, wording at 59 s, 60 s, 59 min and 60 min.
  - Done when: the CLI shows the right phase for a real Session through a prompt, a permission and an end.
- **34.2 Where it shows** (haiku)
  - Files: `crates/app/src/session_bar.rs` (`entries`, `terminal_tip`), `crates/app/src/live_card.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - Entries keep mark and number only, as the user decided. Their tooltip gets one more line: "working 12 min · context 41%".
  - The Session card shows both at the right of its header, and a thin meter under it for the context, coloured by `status_bar_model::level` (amber from 75%, red from 90%) and always with the number. Folded cards show the time only.
  - The status bar keeps showing the focused Session's context.
  - Tests: the texts with each part missing; levels.
  - Done when: the context and time of every Session can be read from the Sessions view without focusing one.

### Phase 35: Search past Sessions
- **35.1 The index and `kiln search`** (sonnet)
  - Files: new `crates/core/src/search.rs`, `crates/core/src/dirs.rs`, new `crates/cli/src/search.rs`, `crates/cli/src/main.rs`, `docs/FORMATS.md` (new "Search index"), `docs/CLI.md`.
  - FTS5 is in the build (`libsqlite3-sys` 0.41, bundled, sets `SQLITE_ENABLE_FTS5`). The index is its own file, `<data>/search/<workspace hash>.sqlite`, not a table in the ticket index: it is much larger, and that schema and its lock stay as they are. Deleting it loses nothing.
  - What goes in, one row per piece with Session, time and kind: prompts, commands, touched files, each turn's last message, the Session's Ticket and its title, all from the event log; and Claude's other replies from the transcripts. No thinking, no tool output, no file contents. At most 8 KiB a row.
  - **Kiln keeps no copy of its own.** The event logs last, so prompts, commands, files and final messages stay findable. The other replies are found while Claude Code keeps the transcript (`cleanupPeriodDays`); rows of a transcript that is gone are removed at the next sync. So no new place holds secrets for longer, and there is nothing to clear.
  - Synced when searching starts, by offset per file, off the UI thread, in batches that can be stopped. What is already in is searchable while the rest is read, and the result says so.
  - The query: each word must occur, the last one as a beginning, quotes keep a phrase together. Every word is passed quoted, so no FTS syntax from the user reaches SQLite. Case and accents do not count.
  - Results are grouped per Session, best match first and newer first among equals: Session, Ticket, time, folder, up to three excerpts with the match marked.
  - `kiln search <words> [--ticket id] [--kind prompt|reply|command|file] [--limit 20] [--rebuild] [--json]`.
  - Tests: each kind, phrase, beginning, accents, FTS characters in the query, a deleted transcript, a log that grew, another Workspace's Sessions, a broken index file. Measure size and time on the dev PC's real history, read only, and write the numbers in the commit body.
  - Done when: a word from a week-old prompt is found in under 200 ms once the index is there.
- **35.2 The search box** (sonnet)
  - Files: new `crates/app/src/search_panel.rs`, `crates/app/src/terminal_window.rs` (beside `quick_open`), `crates/app/src/app.rs` (title bar button), `crates/app/src/live_card.rs`, `crates/app/src/terminal_area.rs` (`KEYMAP`), new `crates/app/src/e2e/search.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - "Search" in the title bar and Ctrl+Shift+S (Cmd+Shift+S) open one box in the way Ctrl+P does. Results come while typing, 150 ms after the last key; an older answer never replaces a newer one. Up, Down, Enter and Esc work.
  - A row: Session, Ticket, date, and the excerpt with the match in bold. "Still reading older Sessions" shows while the index catches up.
  - Enter on a living Session focuses its terminal. On an ended one it opens its Session card, in the Sessions view of 23.2, with Ticket, changed files and diff; that view takes one Session older than its 24 hours when it is asked for.
  - No filters in the box beyond the words. The CLI has them.
  - Tests: order of answers, keys, empty, nothing found. e2e: search a prompt of an ended Session and open its card.
  - Done when: work from last week is found and its diff opened without the mouse.

### Phase 36: Pictures and files into a terminal
- **36.1 Paste a screenshot** (sonnet)
  - Files: new `crates/core/src/pasted.rs`, new `crates/core/src/terminal/type_path.rs`, `crates/core/src/terminal/keys.rs` (`image_paste_key` goes), `crates/core/src/dirs.rs`, `crates/app/src/terminal_view.rs` (`paste`), `docs/FORMATS.md`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - With an image and no text on the clipboard (`ClipboardEntry::Image`), it is saved to `<data>/pasted/<date>-<time>-<n>.png` (or its own format when it is not PNG) and the path is pasted, without Enter. In any terminal, Claude or shell. Saved off the UI thread; typing meanwhile stays in order.
  - Text wins when both are there, as spreadsheets put a picture beside the text.
  - Deleted after 7 days, when Kiln starts. Nothing in the Workspace and nothing in the user's repository. Over 32 MB it is refused, with a notice.
  - `type_path`: quotes a path for what runs there. Claude: as it is, in double quotes when it has spaces. PowerShell, `cmd` and POSIX shells: by their own rules. A path with a line break or control character is refused.
  - To check with a real Claude Code: whether it attaches a pasted image path by itself. If it asks for permission to read outside the project, add only this folder to `permissions.additionalDirectories` in `agent_settings_json`; that is `session/launch.rs`, which no other sub-phase of the step touches.
  - Tests: quoting per shell with spaces, quotes, `$` and `%`; text and image together; clean-up by age; refusals.
  - Done when: a screenshot pasted into Claude Code is described correctly by it, on Windows and one other system.
- **36.2 Drop a file on a terminal** (haiku)
  - Files: `crates/app/src/terminal_window.rs` (`terminal_surface`), `crates/app/src/terminal_view.rs`, new `crates/app/src/e2e/drop.rs`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - Dropping files from the system (`gpui::ExternalPaths`) on a terminal types their paths, through `type_path` of 36.1, with a space between and after them, and no Enter. That terminal gets the focus. The pane shows the accent border while a file is over it.
  - Copied files that are pasted (`ClipboardEntry::ExternalPaths`) do the same.
  - The drop goes to the terminal under the pointer. Dragging a tab (`DragTab`) works as before. On File, diff and document panes nothing happens.
  - Tests: one, several, one refused; the right pane of a split.
  - Done when: a file dragged from Explorer, Finder and a Linux file manager gives its path.

### Phase 37: Text size and find
- **37.1 Terminal text size** (haiku)
  - Files: `crates/core/src/settings.rs`, `crates/core/src/validate.rs` (`validate_settings`), `crates/app/src/settings_view.rs`, `crates/app/src/app.rs` (`settings_saved`), `crates/app/src/terminal_view.rs` (`FONT_SIZE`, `Metrics`, `paint_snapshot`), `docs/USER_GUIDE.md`.
  - `terminal_font_size`, whole numbers 9 to 28, 14 by default. In Settings only, as the user asked: a number field with minus and plus. No shortcut and no Ctrl+wheel.
  - One value for all terminals, in a GPUI global that `TerminalView` reads when it measures. On save every open terminal takes it: cells are measured again, the pty is resized once, scrollback stays. Text above the terminal, and the rest of the app, does not change.
  - Tests: limits, the round trip, rows and columns after a change, the scroll position held.
  - Done when: saving 18 changes all open terminals at once, and a running Claude redraws properly.
- **37.2 Find in a terminal** (sonnet)
  - Files: new `crates/core/src/terminal/find.rs`, new `crates/app/src/find_bar.rs`, `crates/app/src/terminal_view.rs`, `crates/app/src/terminal_area.rs` (`KEYMAP`, `bind_keys`), new `crates/app/src/e2e/find.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - Ctrl+Shift+F (Cmd+F on macOS) opens a small bar at the top right of the terminal, over it, so nothing resizes: text, "3 of 17", up, down, close. Ctrl+F stays the program's. "Filter tickets" moves from Ctrl+Shift+F to Ctrl+Shift+L; on macOS it stays.
  - It starts at the newest match and goes up with Enter, down with Shift+Enter, round at the ends. Plain text, no pattern language. Capitals count only when the text has one.
  - Core: `alacritty_terminal`'s `RegexSearch` with the text escaped, over scrollback and screen, wrapped lines included. At most 1,000 matches ("1,000+"). Off the paint path; with new output it searches again at most every 250 ms and keeps the current match.
  - Matches are tinted and the current one is strong; the view scrolls to it only when it is out of sight. Esc closes, clears the marks and gives the terminal the focus where the user is reading.
  - A full-screen program keeps its own history: there only the screen is searched, and the bar says "this screen only".
  - Tests: wrapped lines, wide characters, regex characters, capitals, output while searching, history that falls off the end, the cap.
  - Done when: a word 10,000 lines up is found in under 100 ms.

### Phase 38: What Sessions left running
- **38.1 Processes and ports, in core** (sonnet)
  - Files: new `crates/core/src/processes.rs`, `crates/core/src/folders/mod.rs` (`ProcessTable`, `Proc`).
  - `ProcessWatch::update(terminals) -> Vec<Left>`: per Session the processes under its shell that are neither the shell, nor the agent, nor something the agent runs for itself (its hooks, the statusline, MCP servers, Kiln's browser), and that are at least 10 s old. A tree of them is one entry, named after the topmost.
  - It remembers what it saw, by pid and start time, so a server that outlives its terminal is still listed with its Session number, marked "terminal closed". Only for as long as Kiln runs; nothing is stored, and after a restart only living terminals' processes are known.
  - Ports: the listening TCP ports of the tree. Linux: `/proc/net/tcp` and `tcp6` against `/proc/<pid>/fd`. macOS: `lsof -nP -iTCP -sTCP:LISTEN -F pn`. Windows: `netstat -ano -p TCP` and `TCPv6`; a listening line is known by its remote port 0, as the word is translated. No new crate; at most every 5 s and only while the list is on screen.
  - `stop(entry)`: pid and start time must still match, or nothing is stopped. The tree gets a polite end first (SIGTERM; on Windows `taskkill` on each process of the tree, never `/T`: it would follow reused parent IDs), and after 3 s a hard one. Never the shell, the agent or a process Kiln did not see under one of its terminals.
  - Tests with real children: a listener, a grandchild, one that outlives its shell, a reused pid, one that ignores SIGTERM; each port parser from fixtures, a German `netstat` among them.
  - Done when: a dev server started by an agent is listed with its port and stops with its children on all three systems.
- **38.2 The list** (sonnet)
  - Files: new `crates/app/src/processes_panel.rs`, `crates/app/src/ticker.rs` (`Place`), `crates/app/src/terminal_area.rs` (`PollJob`), new `crates/app/src/e2e/processes.rs`, `docs/UI.md` ("Status"), `docs/USER_GUIDE.md`.
  - A quiet button in the status bar, `2 running`, for all Sessions together, only when there is something. It grows the list out of itself, as `usage_panel.rs` does; never open together with the other panels there.
  - A row: Session number, command (in full in its tooltip), folder, how long, ports as `:5173` which open `http://localhost:5173` in the default browser, and **Stop** set apart at the right. Those whose terminal is closed come first.
  - Stop asks nothing: it is a click on a named thing. The row says "Stopping", then pulses and goes, or says why not.
  - Tests: rows, order, one panel at a time. e2e with a real listener.
  - Done when: a forgotten server on port 3000 is found and stopped in two clicks.

### Phase 39: Views
- **39.1 Maximise a pane** (sonnet)
  - Files: `crates/core/src/layout.rs` (`Layout`), `crates/core/src/windows.rs`, `crates/app/src/terminal_window.rs` (`render_node`), `crates/app/src/terminal_area.rs` (`KEYMAP`), new `crates/app/src/e2e/maximise.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - Ctrl+Shift+M (Cmd+Shift+M) fills the terminal area with the focused pane, and again brings the split back with the same sizes. Session bar, title bar and status bar stay.
  - `Layout::maximised: Option<PaneId>`, per window. Not stored: Kiln starts with the splits in sight. The other terminals keep running at their old size and are not resized.
  - Shown by a small icon button at the right of the folder line's row, over the pane, "Restore the split (2 more panes)". A single pane does nothing.
  - It ends when a hidden pane gets the focus (Session bar, focus shortcut, notification, card), on a split, on a drop, and when the pane closes. A hidden tab can never have the focus.
  - Tests: in `layout.rs` with the random operations test in `windows.rs`; e2e: maximise, press another Session in the bar, the split is back.
  - Done when: that passes, and no terminal is resized twice.
- **39.2 Side-by-side diff** (sonnet)
  - Files: `crates/core/src/git/patch.rs` (`rows`, `Row`), `crates/app/src/diff_view.rs` (`rebuild_rows`, `render_row`), `crates/core/src/ui_state.rs`, new `crates/app/src/e2e/split_diff.rs`, `docs/FORMATS.md` ("UI state file"), `docs/UI.md`, `docs/USER_GUIDE.md`.
  - A switch in the diff tab's header, **One column** and **Two columns**, 28 px. The choice is kept in `ui.json` for all diff tabs. The diff sidebar stays in one column: it is too narrow.
  - `split_rows(patch, expanded)`: removed lines left, added ones right, a run of removals paired with the additions after it line by line, the rest empty and hatched; unchanged lines on both sides, gaps and headers across. Pairing is by position, no similarity guess.
  - One virtualised list, so the sides cannot drift apart. Long lines scroll sideways together. Under 700 px it shows one column and the switch says why.
  - Selecting and opening at a line work on either side.
  - Tests: pairing for replace, add, delete, several hunks, no newline at the end, a new and a deleted file; that both modes hold the same lines. Screenshots in both themes.
  - Done when: a 5,000-line diff scrolls as smoothly as in one column.

### Phase 40: Ticket timeline
- **40.1 In core and the CLI** (sonnet)
  - Files: new `crates/core/src/timeline.rs`, new `crates/cli/src/timeline.rs`, `crates/cli/src/main.rs`, `docs/FORMATS.md` (new "Timeline", derived and not stored), `docs/CLI.md`.
  - Entries, oldest first, over all Sessions bound to the Ticket now: Session started and ended, prompt (400 characters), edits, check runs, commits, decisions asked and answered. From the event logs, the digest and the card log. No git call and no model.
  - Edits between two other entries of one Session are one entry: "edited 6 files", with the files in it. Reads, searches and other commands are left out: they are the activity log.
  - Commits: a `git commit` part of a command (`shellcmd.rs`) that succeeded, with hash and subject from its `[branch hash] subject` line; when the output has none, "committed" without a hash. A commit the user made elsewhere is not in the logs and is not shown.
  - Entries of Sessions that ran at the same time are mixed by time, and each names its Session. At most the newest 2,000.
  - `kiln timeline <ticket> [--json]`, and `--session <id>` for one Session.
  - Tests: two Sessions at once, grouping, commit forms (`-m`, heredoc, `--amend`, failed, quiet, through `rtk`), a rebound Session, a missing log.
  - Done when: the timeline of a real Ticket matches its Sessions and `git log`.
- **40.2 In the Ticket** (sonnet)
  - Files: new `crates/app/src/timeline_view.rs`, `crates/app/src/sidebar.rs` (`render_detail`), new `crates/app/src/e2e/timeline.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - A folded section "Timeline" in the Ticket detail that grows in place: newest first here, since the user asks what happened last, by day, one line each with icon, time, Session number and text. A line opens where it leads: prompt and Session the terminal or the Session card, edits their files and diff, a decision its card.
  - Read when opened and every 5 s while open, off the UI thread; 50 lines, then "Show older". What is being read does not move when a line comes in.
  - Only where Tickets are on (`tickets_enabled`). Without them the CLI has it.
  - Tests: days, order, held position. e2e: two Sessions of one Ticket, a failed and a passed test between them.
  - Done when: a Ticket worked on for three days reads as its story, top to bottom.

### Phase 41: Images and diagrams
- **41.1 Images** (sonnet)
  - Files: `crates/app/src/file_view.rs` (`State`), `crates/core/src/md.rs` (`Tag::Image`), `crates/app/src/markdown.rs` (`render_block`), new `crates/app/src/image_view.rs`, `docs/USER_GUIDE.md`.
  - PNG, JPEG, GIF (first frame), WebP, BMP and SVG open as a picture in a File tab: fitted to the pane, a click switches to full size, scrolled when larger, on a checked ground where transparent, with size and format in the header. SVG also has **Raw**, as it is text. Through GPUI's own `img`; add no decoder without a stated reason, and leave a format out if GPUI cannot show it.
  - An image that changes on disk is shown again, as text is (30.2).
  - Limits: 50 MB and 100 megapixels, checked from the header before decoding, off the UI thread; over that, a line that says so and "Open in external editor".
  - In Markdown, an image alone in its paragraph is shown when its path is a file: relative to the document, at most the width of the column. An image within a line, a missing file, or one on the web stays the text link it is now. Nothing is loaded from the network.
  - Tests: kinds, limits, a broken file, relative and escaping paths, reload.
  - Done when: a README with screenshots reads as it does on GitHub, except for web images.
- **41.2 Mermaid diagrams** (sonnet)
  - Files: `crates/app/src/markdown.rs`, `crates/app/src/webview.rs`, `crates/app/src/file_view.rs`, `crates/app/src/doc_view.rs`, new `vendor/mermaid/` with its licence, `MANUAL-CHECKS.md`, `docs/USER_GUIDE.md`.
  - GPUI cannot draw them and there is no Rust renderer to rely on, so they are not drawn in the page. A `mermaid` block stays readable as code and gets a button **Show diagram**, which opens it in the HTML helper window (ADR-0003, never inside a tab).
  - Kiln writes a page to a temporary file with the diagram's text and `mermaid.min.js`, one pinned version kept in `vendor/`, MIT. That is the heavy part, several MB: say the size in the commit body, and stop and report if it adds more than 5 MB to the installer.
  - The page loads nothing from the network, by a content security policy; the text goes in as data, escaped, with Mermaid's `securityLevel: "strict"`. A diagram that does not parse shows Mermaid's message.
  - Tests: the block is found, escaping of `</script>`, the policy is there; the helper loads the page (`--exit-on-load`), skipped with a message where no webview exists.
  - Done when: a flowchart and a sequence diagram from a real document show on all three systems, offline.

### Phase 42: Before and after screenshots
- **42.1 Capture, in core** (sonnet)
  - Files: new `crates/core/src/cdp/capture.rs`, new `crates/core/src/page_shots.rs`, `crates/core/src/dirs.rs`, `docs/FORMATS.md` (new "Page screenshots").
  - Which pages: those the Session itself opens in its own browser (ADR-0008, needs the Playwright command in Settings). Kiln starts no server and opens no page. Without that browser there is no comparison.
  - A connection of its own, as `PageWatch` has: once a page loaded and nothing moved for 1 s, `Page.captureScreenshot` of the visible part as PNG, at most once every 3 s per page. It does not scroll, resize or click, so the agent's work is not disturbed.
  - Per page (address without query and fragment) and viewport size: the **first** picture of the Session and the **latest** one. A picture equal to the last is not kept again. A pair counts as before and after only when the Session edited a file between the two; otherwise the page has no "before", and that is said.
  - `<data>/page-shots/<session>/` with `index.json` (`version`, pages, times, sizes). At most 20 pages and 100 MB a Session. Deleted at the age of the git snapshots (`Settings::snapshot_prune_days`). They can show private data, so they stay out of the Workspace.
  - Tests with `cdp/fake.rs`: load, a page that never rests, two sizes, equal pictures, the limits, a closed browser; one with a real browser, skipped with a message where there is none.
  - Done when: a page opened, edited and opened again gives one right pair.
- **42.2 Side by side** (sonnet)
  - Files: new `crates/app/src/page_shots_view.rs`, `crates/app/src/live_card.rs`, `crates/app/src/terminal_area.rs` (`watch_pages`, `stop_browser_of_ended`), new `crates/app/src/e2e/page_shots.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
  - A section "Pages" on the Session card, only when there is a pair: address, times, and the two pictures small, **Before** and **After**. A click grows them in place to the panel's width, one above the other when it is narrow.
  - A page without a "before" shows its latest picture with "first seen after the change". No marking of differences.
  - Capturing starts and ends with the Session's browser. No setting: it only looks at a browser the user turned on.
  - Tests: pair, no before, several pages, files gone. e2e with written pictures; screenshots in both themes.
  - Done when: a changed button can be judged from the card without starting the app.

### Phase 43: WSL Sessions in the Windows app
**Blocked.** It cannot be verified: WSL on the dev PC is stopped, whether it stays is on the user's own list in `STATUS.md`, and CI has no WSL. The user has to say that it stays and may be started. Then check first what is marked "check", and correct this text before building.

- **43.1 Start, paths and hooks, in core** (sonnet)
  - Files: new `crates/core/src/wsl.rs`, `crates/core/src/session/launch.rs` (`prepare_session_opts`, `agent_settings_json`), `crates/core/src/session/typed.rs`, `crates/core/src/git/mod.rs`, `crates/core/src/folders/mod.rs`, `docs/FORMATS.md`.
  - The terminal is `wsl.exe -d <distribution> --cd <path>`, with the shell of that distribution. Claude Code is the one installed there.
  - Hooks: the Windows `kiln-hook.exe`, called through WSL's interop by its `/mnt/...` path, so that it writes the same event log and nothing is installed in Linux. `KILN_SESSION` and `KILN_DATA_DIR` go through `WSLENV`. Check: interop turned off, the time one call takes, and paths with spaces.
  - Paths: Linux paths in payloads stay as they are in the log and are mapped at the edge, `/home/u/x` to `\\wsl.localhost\<distribution>\home\u\x` and `/mnt/c/x` to `C:\x`, both ways.
  - Git runs inside the distribution (`wsl.exe -d <distribution> git`): over the network share it is slow and refuses the folder's owner.
  - Tests: the mapping both ways, the command lines, the environment; one real run, skipped with a message without WSL.
  - Done when: a Claude Session in WSL has an event log, a Primer and a diff.
- **43.2 In the app** (sonnet)
  - Files: `crates/app/src/session_bar.rs` (`Popover`), `crates/app/src/terminal_area.rs` (`launch_session`), `crates/app/src/terminal_header.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
  - Windows only, and only with a distribution installed: "In Ubuntu" in the right-click menu of the Claude and Shell buttons. The plain buttons start where the focused terminal is, so also in WSL. The folder line reads `Ubuntu: ~/code/shop`.
  - Paths in such a terminal open their file; restore starts it in WSL again.
  - Tests: the menu, folder text, restore. By hand: a real Session with hooks, diff, check runs and restore.
  - Done when: a Session in WSL cannot be told from another one, except by its folder line.

## Later
Brain retrieval, ticket compaction, code signing and auto-update, agent adapters (Codex, Copilot), theming.
