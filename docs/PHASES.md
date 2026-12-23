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

## Phase 21: Know what happened (user, 2026-12-22)
- **21.1** Proof of checks: detect test, build and lint runs in a Session; the status bar shows the latest result with its scope, e.g. `745/745 pass (kiln/tests/*)`, and marks it out of date once files change after it; opens a log of the runs. Counts only as the tool printed them, never guessed.
- **21.2** Warnings: destructive commands pinned at the top of the activity section and shown on cards; collision warnings when two Sessions edit the same files or one runs destructive git in a checkout another uses.

## Phase 22: Live Session card and restore (user, 2026-12-22)
- **22.1** One card per Session that updates while it works (what changed and why, checks, warnings), opened at any time by a small button. It replaces explanations in code: a Setting tells agents, through the Primer, not to write code comments and to explain on the card instead. Existing comments are left alone.
- **22.2** Restore Sessions after a restart: reopen terminals in their folders and layout and resume Claude conversations (`claude --resume`). Reverses part of 14.1 and 15.2, so it needs an ADR.

Decided against for now: comments on diff lines, a "since you last reviewed" queue, a separate needs-you inbox (cards and alerts cover it), mobile app, plugin marketplace, worktree management, auto-approval.

## Later
Brain retrieval, ticket compaction, code signing and auto-update, agent adapters (Codex, Copilot), theming.
