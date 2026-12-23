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
| P2.5 Keep agents running | decided in [ADR-0016](adr/0016-closing-the-window-keeps-sessions.md), built later |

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
  - The conversation is the last main-agent `session_id` in the Session's log, since `/clear` changes it; `SessionRecord::agent_session` keeps the first and does not change. It must be ASCII letters, digits and `-`, as it goes onto a command line.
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

## Later
Keep agents running after the window closes ([ADR-0016](adr/0016-closing-the-window-keeps-sessions.md)), and the rest of [next-round.md](next-round.md), Parts 2 and 3. Brain retrieval, ticket compaction, code signing and auto-update, agent adapters (Codex, Copilot), theming.
