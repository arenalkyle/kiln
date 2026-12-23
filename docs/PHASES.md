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

## Phases 21 and 22: next round
Not started. Scope, decisions and open questions: [next-round.md](next-round.md).

## Later
Brain retrieval, ticket compaction, code signing and auto-update, agent adapters (Codex, Copilot), theming.
