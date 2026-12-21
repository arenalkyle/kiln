# STATUS

_Last updated: 2026-12-21_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

- **Done**: Phase 1 spike (`spike/`, gpui 0.3.0, Rust 1.100.1): terminal with pixel scroll, SGR mouse, detach/re-dock; markdown cards; on-demand `wry` HTML view; CDP screencast with take-over. CI green with GUI smoke on Windows, macOS, Linux. CLAUDE.md crate rules written. Gate passed: keep GPUI ([ADR-0003](docs/adr/0003-phase-1-gate-keep-gpui.md)).
- **In progress**: 2.1 (Cargo workspace, CI matrix, settings, Workspace model).
- **Next**: 2.2 first-run and Settings screens.
- **Open**: manual checks (trackpad, Claude Code TUI feel, IME/CJK, emoji) not yet run on any OS.
