# STATUS

_Last updated: 2026-12-21_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Formats: [docs/FORMATS.md](docs/FORMATS.md) · CLI: [docs/CLI.md](docs/CLI.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

- **Done** (CI green on Windows, macOS, Linux incl. GUI smoke):
  - Phase 1 spike; gate passed, keep GPUI ([ADR-0003](docs/adr/0003-phase-1-gate-keep-gpui.md)).
  - Phase 2: Cargo workspace (`core`, `app`, `cli`, `hook`), settings, Workspace + `.kiln/`, first-run and Settings screens.
  - Phase 3: round-trip-safe Ticket files, IDs, deps, Ready, SQLite index + watcher, duplicate-ID renumbering, `kiln` ticket CLI.
  - Phase 4: terminal service in core, splits/tabs/layouts, multi-window detach/re-dock, scroll regression tests.
  - Phase 5: std-only hook + event log, Session lifecycle and binding, Primer at SessionStart (verified with real `claude`), drift → Decision cards, stale Sessions.
  - 6.1: ticket sidebar (Ready/In Progress/Blocked/Done, virtualised, filter), quick-create with `#label !priority`, ticket detail with comments and Start Session.
- **In progress**: 6.2 header chips, Working Doc, External ticket stubs.
- **Next**: 7.1 git snapshots, session/ticket diffs, worktrees.
- **Open**: manual checks in MANUAL-CHECKS.md not run by a human (trackpad feel, Claude Code TUI, IME/CJK, folder pickers, keybindings).
