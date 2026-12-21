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
- **Landed on `main` (2026-12-21)**: 9A.1, 9A.2, 10.1, 11.1, 12.1, 13.1 (each CI-green on 3 OSes; 12.1 Playwright MCP off by default). CI: Linux runs on the self-hosted WSL runner `kiln-wsl` (label `kiln-linux`, push only, fork PRs stay hosted); lint and test are separate jobs; rust-cache saves only on `main`.
- **In progress**:
  - CI speed-up `ci/faster-windows`: smoke as its own job, best-effort Windows Defender exclusion. Run 50906486240 pending; land on `main` when green on 3 OSes.
  - 9B.1 design tokens (`wt/9b.1`, approved) and 9B.2 first slice (`wt/9b.2`: quiet focus outline, terminal colours from theme), rebased on `main` as `ci/9b.2`. e2e baselines for macOS/Linux must be refreshed from the CI artifacts (`e2e-Linux`, `e2e-macOS`) into `crates/app/e2e/<os>/`. **Stop and show the user screenshots after 9B.2** before going on. Rest of 9B.2 (sidebar, cards, session header, screen check) not started.
  - 10.2 Catch-up brief (`claude -p` summaries, 7-card cap, "Catch up" popover, end-of-day variant; a hand-closed terminal is not a failed Session) on `wt/10.2`: not yet CI-run; the new header button makes e2e baselines stale.
- **Next**: land faster-windows, then 9B.1/9B.2 (baselines, user screenshot review), then 10.2, 11.2, 12.2, 13.2.
- **Watch**: known rare `windows` smoke failure (`detach moved the scrolled-up viewport`, 1 in ~40, cause unknown, no retry); installed Windows app opens a console that kills Kiln when closed; GUI apps on macOS/Linux may not find `claude` on PATH; the WSL runner is offline when WSL is stopped. Repo is still public.
- **Open**: manual checks in MANUAL-CHECKS.md not run by a human (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings).
