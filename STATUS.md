# STATUS

_Last updated: 2026-12-21_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Formats: [docs/FORMATS.md](docs/FORMATS.md) · CLI: [docs/CLI.md](docs/CLI.md) · UI decisions: [docs/UI.md](docs/UI.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

- **Done** (CI green on Windows, macOS, Linux incl. GUI smoke):
  - Phase 1 spike; gate passed, keep GPUI ([ADR-0003](docs/adr/0003-phase-1-gate-keep-gpui.md)).
  - Phase 2: Cargo workspace (`core`, `app`, `cli`, `hook`), settings, Workspace + `.kiln/`, first-run and Settings screens.
  - Phase 3: round-trip-safe Ticket files, IDs, deps, Ready, SQLite index + watcher, duplicate-ID renumbering, `kiln` ticket CLI.
  - Phase 4: terminal service in core, splits/tabs/layouts, multi-window detach/re-dock, scroll regression tests.
  - Phase 5: std-only hook + event log, Session lifecycle and binding, Primer at SessionStart (verified with real `claude`), drift → Decision cards, stale Sessions.
  - Phase 6: ticket sidebar + quick-create + detail; header chips per Session; Working Doc viewer with in-place block edits, HTML via helper webview; External ticket stubs ([ADR-0004](docs/adr/0004-working-doc-and-external-ticket-stubs.md)).
  - Phase 7: git snapshots via temp index + `refs/kiln/` ([ADR-0005](docs/adr/0005-git-snapshots.md)), Session/Ticket diffs, worktree per Ticket, shared-checkout card; diff panel + virtualised diff tab; file activity log; `kiln diff/activity/worktree/git prune`.
  - Phase 8: card component + cards popover (filters, expand, options), Session result Info cards (opt-in per Ticket, in local `ticket_prefs.json`), attach result to Working Doc (`results.md` for HTML/URL docs). Ticker strip per window (needs-you first, decision/info badges, running Sessions, token usage 5h/7d; `kiln usage`).
  - Phase 9: reviewer runner (Codex/Copilot CLI, command overridable in Settings), fixed prompt, JSON findings → Decision cards; `kiln review`, diff panel Review (CLI flags unverified against real CLIs, see MANUAL-CHECKS). Accept queues the finding and the app pastes it into the Session's agent terminal only when safe (never at a permission prompt or a shell); dismiss keeps it from coming back; `kiln cards deliveries`.
- **In progress** (none on `main`; all paused, committed on local branches and pushed to `ci/` unless noted):
  - 9A.1 nextest + parallel smoke (local `main`): 3-OS CI green on `ci/9a.1-diag`; macOS SIGBUS repeat run not yet checked; one local commit unpushed. Open: rare `windows` scenario failure (`detach moved the scrolled-up viewport`). Details in that branch's `HANDOFF.md`.
  - 9A.2 headless e2e screenshots (`wt/9a.2`): 3-OS CI green; needs 9A.1 first. `--smoke` stays.
  - 9B.1 design tokens + motion helpers (`wt/9b.1`): **waiting for the user's screenshot review**; CI pending, macOS/Linux baselines need refreshing.
  - 10.1 catch-up facts (`wt/10.1`), 11.1 command path detection (`wt/11.1`), 12.1 Chromium + Playwright MCP wiring, off by default (`wt/12.1`): CI pending.
  - 13.1 installers (`wt/13.1`): package run green; normal CI pending. Nothing released.
- **Next**: finish and land 9A.1, then 9A.2, then the other branches one at a time (each green on 3 OSes); then 9B.2, 10.2, 11.2, 12.2, 13.2.
- **Watch**: installed Windows app opens a console window that kills Kiln when closed; GUI apps on macOS/Linux may not find `claude` on PATH.
- **Open**: manual checks in MANUAL-CHECKS.md not run by a human (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings).
