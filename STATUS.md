# STATUS

_Last updated: 2026-12-21_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

- **Done**: Phase 1 spike (`spike/`, gpui 0.3.0, Rust 1.100.1): terminal with pixel scroll, SGR mouse, detach/re-dock; markdown cards; on-demand `wry` HTML view; CDP screencast with take-over. CI green with GUI smoke on Windows, macOS, Linux. 2.1 foundations: Cargo workspace (`core`, `app`/`kiln-desktop`, `cli`/`kiln`, `hook`/`kiln-hook`), CI matrix with app smoke green on 3 OSes, settings.toml in OS config dir, Workspace init/open with `.kiln/` and lock ([docs/FORMATS.md](docs/FORMATS.md)). 2.2 first-run (open/create/convert Workspace) and Settings screens (gpui-component 1.1.0), validators in core, default prefix `kiln`. 3.1 ticket file format: round-trip-safe parse/write, IDs + children with locked `create_ticket`, `blocks` deps, Ready, kyle-hub legacy mapping ([docs/FORMATS.md](docs/FORMATS.md)). 3.2 SQLite index (rebuild, incremental sync, watcher), duplicate-ID renumbering, `kiln` ticket CLI with `--json` ([docs/CLI.md](docs/CLI.md)); `ready` 14 ms warm on 2k tickets. 4.1 terminal service in core (pty + emulator, snapshots, wake-ups), split panes, tabs, keymap, saved layouts (`last` restored on start). 4.2 multi-window: detach/re-dock/move tabs, window close re-docks, layout v2 with windows, scroll regression tests (automated stand-ins for 1.1 manual items 1,2,3,5,7). CLAUDE.md crate rules written. Gate passed: keep GPUI ([ADR-0003](docs/adr/0003-phase-1-gate-keep-gpui.md)).
- **In progress**: 5.1 hook binary, event log, Session lifecycle and binding.
- **Next**: 5.2 Primer at SessionStart, drift → Decision card.
- **Open**: manual checks (trackpad, Claude Code TUI feel, IME/CJK, emoji) not yet run on any OS.
