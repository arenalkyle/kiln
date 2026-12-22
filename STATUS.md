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
- **Landed on `main` (2026-12-21)**: 9A.1, 9A.2, 9B.1, 9B.2 (design tokens, restyle per docs/UI.md), 10.1, 10.2 (Catch-up brief), 11.1, 11.2 (Script cards), 12.1 (Playwright MCP off by default), 12.2 (Browser screencast panel), 13.1, 13.2 (README, user guide, no console window on Windows). All phases in docs/PHASES.md are done. CI: Linux runs on three self-hosted WSL runners (label `kiln-linux`, push only, fork PRs stay hosted).
- **Approved by the user**: the 9B.2 and Catch up screenshots; `claude -p` summaries stay on by default (`summary_command = "off"` disables).
- **In progress**: fixes for Linux (title bar when the compositor draws none; typed folder path when there is no portal picker; `.deb` recommends `xdg-desktop-portal-gtk`). Committed; clippy and tests pass on Windows, CI result pending (the run on the earlier commit 2401669 failed all three Ubuntu jobs; the fix run is still queued), not yet seen on screen.
- **Installed on the dev PC** (not released): CI-built 0.0.0 Windows installer (first launch not yet checked); in WSL, a per-user local build with the Linux fixes (`~/.local/lib/kiln`).
- **In progress (UI overhaul)**: 14.1 (ADR, remove worktrees and layouts) and 17.1 core (shell folder, repo tracking), in parallel worktrees; logo drafts and 19.2 statusline check alongside.
- **Next**: rest of Phases 14 to 19, decisions in [docs/UI-OVERHAUL.md](docs/UI-OVERHAUL.md). No LICENSE file (Cargo.toml says `MIT OR Apache-2.0`), no app icon.
- **UI gaps vs docs/UI.md**: some hit targets under 28 px; Ticket writes, attach result and Session start still on the UI thread; some motion effects missing (GPUI 0.3.0 limits or not done). Catch-up popover never rendered or tested; live `claude -p` call untested. Script card and Browser panel have never been seen on screen.
- **Watch**: `systemd-timesyncd` disabled in WSL to stop the clock stepping backwards; rare `windows` smoke failure (`detach moved the scrolled-up viewport`); Changing Workspace from Settings still needs a system folder picker; WSL's `~/.local/bin/cc` shim breaks release builds (use `CC=/usr/bin/gcc`); a taskbar pin of the running Windows window (not the Start menu shortcut) starts `kiln-desktop.exe` and can flash a console. Repo is still public.
- **Open**: manual checks in MANUAL-CHECKS.md not run by a human (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings).
