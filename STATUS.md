# STATUS

_Last updated: 2026-12-21_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

- **Done**: Phase 1 spike (`spike/`, gpui 0.3.0, Rust 1.100.1): terminal with pixel scroll, SGR mouse, detach/re-dock; markdown cards; on-demand `wry` HTML view; CDP screencast with take-over. CI green with GUI smoke on Windows, macOS, Linux. 2.1 foundations: Cargo workspace (`core`, `app`/`kiln-desktop`, `cli`/`kiln`, `hook`/`kiln-hook`), CI matrix with app smoke green on 3 OSes, settings.toml in OS config dir, Workspace init/open with `.kiln/` and lock ([docs/FORMATS.md](docs/FORMATS.md)). 2.2 first-run (open/create/convert Workspace) and Settings screens (gpui-component 1.1.0), validators in core, default prefix `kiln`. CLAUDE.md crate rules written. Gate passed: keep GPUI ([ADR-0003](docs/adr/0003-phase-1-gate-keep-gpui.md)).
- **In progress**: 3.1 ticket file format.
- **Next**: 3.2 SQLite index, duplicate-ID renumbering, `kiln` ticket CLI.
- **Open**: manual checks (trackpad, Claude Code TUI feel, IME/CJK, emoji) not yet run on any OS.
