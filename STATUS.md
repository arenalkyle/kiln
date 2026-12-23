# STATUS

_Last updated: 2026-12-23_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Formats: [docs/FORMATS.md](docs/FORMATS.md) · CLI: [docs/CLI.md](docs/CLI.md) · UI decisions: [docs/UI.md](docs/UI.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

- **Done** (CI green on Windows, macOS, Linux incl. GUI smoke):
  - Phase 1 spike; gate passed, keep GPUI ([ADR-0003](docs/adr/0003-phase-1-gate-keep-gpui.md)).
  - Phase 2: Cargo workspace (`core`, `app`, `cli`, `hook`), settings, Workspace + `.kiln/`, first-run and Settings screens.
  - Phase 3: round-trip-safe Ticket files, IDs, deps, Ready, SQLite index + watcher, duplicate-ID renumbering, `kiln` ticket CLI.
  - Phase 4: terminal service in core, splits/tabs/layouts, multi-window detach/re-dock, scroll regression tests.
  - Phase 5: std-only hook + event log, Session lifecycle and binding, Primer at SessionStart (verified with real `claude`), drift → Decision cards, stale Sessions.
  - Phase 6: ticket sidebar + quick-create + detail; header chips per Session; Working Doc viewer with in-place block edits, HTML via helper webview; External ticket stubs ([ADR-0004](docs/adr/0004-working-doc-and-external-ticket-stubs.md)).
  - Phase 7: git snapshots via temp index + `refs/kiln/` ([ADR-0005](docs/adr/0005-git-snapshots.md)), Session/Ticket diffs, diff panel + virtualised diff tab; file activity log; `kiln diff/activity/git prune`.
  - Phase 8: card component + cards popover (filters, expand, options), Session result Info cards (opt-in per Ticket, in local `ticket_prefs.json`), attach result to Working Doc (`results.md` for HTML/URL docs). Ticker strip per window (needs-you first, decision/info badges, running Sessions, token usage 5h/7d; `kiln usage`).
  - Phase 9: reviewer runner (Codex/Copilot CLI, command overridable in Settings), fixed prompt, JSON findings → Decision cards; `kiln review`, diff panel Review (CLI flags unverified against real CLIs, see MANUAL-CHECKS). Accept queues the finding and the app pastes it into the Session's agent terminal only when safe (never at a permission prompt or a shell); dismiss keeps it from coming back; `kiln cards deliveries`.
- **Landed on `main` (2026-12-21)**: 9A.1, 9A.2, 9B.1, 9B.2 (design tokens, restyle per docs/UI.md), 10.1, 10.2 (Catch-up brief), 11.1, 11.2 (Script cards), 12.1 (Playwright MCP off by default), 12.2 (Browser screencast panel), 13.1, 13.2 (README, user guide, no console window on Windows). All phases in docs/PHASES.md are done.
- **Approved by the user**: the 9B.2 and Catch up screenshots; `claude -p` summaries stay on by default (`summary_command = "off"` disables).
- **Linux fixes** (title bar when the compositor draws none; typed folder path when there is no portal picker; `.deb` recommends `xdg-desktop-portal-gtk`): CI green on all three OSes, not yet seen on screen.
- **Installed on the dev PC** (not released): CI-built 0.0.0 Windows installer (first launch not yet checked); in WSL, a per-user local build with the Linux fixes (`~/.local/lib/kiln`).
- **UI overhaul done** (CI green on all three OSes, not yet seen by a human): 14.1 (Session meaning, ADR-0010; worktrees and layouts removed), 14.2 (Session bar), 17.1 (shell folder, repo tracking), 17.2 (diff sidebar), 18.1 (File tabs), 15.1 (drag panes, no Detach), 15.2 (clean launch, window state, terminal header), 16.1 (Tickets off by default), 18.2 (open from anywhere, Ctrl+P). Logo chosen (`assets/logo/`).
- **Also done**: 16.2 (restyle to the artifact, app icons; screenshots in `docs/screenshots/`), 19.1 (one card panel grown from the status bar, Catch-up inside), 19.2 (usage from Claude Code's statusline, activity feed). All phases in docs/PHASES.md are done. CI and the package workflow (all three installers, no release) pass; not seen by a human, icons not checked on an installed app.
- **Round 4 (2026-12-22)**: Windows hooks run without a shell (Claude Code 2.1.139+); Browser button only with a real page; draggable Session numbers, lone-tab window move, divider rubber band; repo-root terminal paths; HTML docs open as file; macOS second-display restore; 28 px hit targets; Ticket/card writes off the UI thread, finished before quit; unsaved edits prompt, or keep a recovery copy on an OS quit; dark editor theme fixed; screenshot baselines for cards, activity, diff, file tabs, light theme; LICENSE-MIT and LICENSE-APACHE.
- **Feedback round** (landed on `main` 2026-12-22, CI green on all three OSes):
  - Scrolling: Windows ships a newer ConPTY (`vendor/conpty`) so full-screen programs such as Claude Code get the wheel; terminals have a draggable scrollbar.
  - Session bar, tabs and headers mark each terminal as Claude or shell; unfocused panes of a split are darkened.
  - `.kiln/` is git-ignored; muted, simpler logo.
  - Desktop notifications when a Claude Session you are not looking at needs you or finishes (OSC 7501 status reports, hook events, bell; verified with Claude Code 2.1.355 that the reports arrive through ConPTY). Two Settings switches.
- **In progress: faster, self-hosted CI** (branch `ci/faster`, not on `main`):
  - Runners: 3 Windows services on the dev PC (`kiln-win-1..3`, user `kiln-ci`, `C:\kiln-ci`), 5 on a dedicated Linux PC (`server-1..5`); macOS stays GitHub-hosted (free: public repo). Kiln's WSL runners are removed. Setup scripts: `.github/scripts/setup-*-runners.*`.
  - Pushes and the owner's same-repo PRs use them; other PRs stay hosted; a job-started hook on each runner enforces it.
  - Done: `target/` kept between runs, superseded runs cancelled, dependency tests merged, one toolchain install at a time.
  - Failing: Windows smoke `windows` scenario hits its 120s limit when run in a service (no desktop); the other 11 not yet seen. Run 51269084628 logs it with `RUST_LOG=info` (temporary, remove). The user rejects pop-up windows on the dev PC and GitHub-hosted runners for this.
  - Next: fix that smoke job; then a shared build folder per job type (jobs rebuild cold on a runner that never built them; proposed, not yet agreed), measure warm times, merge to `main`.
  - Open: WSL is stopped but not disabled (it also holds the LockedAwayGame runners and k3s: keep or move?); Docker Desktop autostart still on.
- **Known limits**: split, sidebar and diff dividers keep a narrow grab area; no rubber band on virtualised lists or terminal scrollback; some motion effects missing (GPUI 0.3.0); no drag back into another window under Wayland; a kill or crash keeps no unsaved text; Team/Enterprise usage percentages unavailable.
- **Unverified**: nothing on screen seen by a human; no notification seen on screen (Windows toast click, the installer's sender registration, Linux and macOS delivery); macOS window restore on a real second display; Browser panel and Script card visuals; live `claude -p` call; Windows has no screenshot baselines (none recorded).
- **Watch**: rare `windows` smoke failure (`detach moved the scrolled-up viewport`); Changing Workspace from Settings still needs a system folder picker; WSL's `~/.local/bin/cc` shim breaks release builds (use `CC=/usr/bin/gcc`); a taskbar pin of the running Windows window (not the Start menu shortcut) starts `kiln-desktop.exe` and can flash a console. Repo is still public.
- **Open**: manual checks in MANUAL-CHECKS.md not run by a human (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings).
