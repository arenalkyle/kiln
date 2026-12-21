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
- **Done since**: 9.2 is on `main`, CI green on all three OSes. 9A.1: `cargo nextest` (hung tests killed, no retries, `.config/nextest.toml`; CI pins 0.9.154), `--smoke` split into 10 scenarios run in parallel processes (`windows` alone: it needs an uncovered window) (`--smoke-scenario <name>`), delivery waits checked with an injected clock. Committed locally; CI not yet green on macOS.
- **Times** (2026-12-21, Windows, 16 cores): tests 22 s -> 8-10 s; smoke 54 s -> 20 s (24 s on 2 cores).
- **Fixed with 9A.1** (Windows 10 ConPTY, found by the parallel smoke): a resize just after a spawn was dropped; closing a starting terminal could hang the UI (likely the unexplained 9.2 hang) and leave a `conhost` spinning at full CPU.
- **Also fixed** (macOS/Linux, also a product bug): threads or processes opening a new index at once deleted it under each other (SIGBUS). The index is now opened under a lock file and rebuilt in place.
- **Next**: 9A.2 (headless e2e), then 9B (UI pass), then 10.1.
- **Open**: manual checks in MANUAL-CHECKS.md not run by a human (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings).
