# STATUS

_Last updated: 2026-12-21_

Plan: [docs/PLAN.md](docs/PLAN.md) · Phases: [docs/PHASES.md](docs/PHASES.md) · ADRs: [docs/adr/](docs/adr/) · Glossary: [GLOSSARY.md](GLOSSARY.md) · Manual checks: [MANUAL-CHECKS.md](MANUAL-CHECKS.md)

- **Done**: 1.1 terminal spike (`spike/`, gpui 0.3.0 on Rust 1.100.1): window-independent terminal handle, pixel scroll, SGR mouse, tab detach/re-dock; 24 unit tests + `--smoke` pass on Windows.
- **In progress**: 1.2 spike (markdown card, `wry` HTML webview, CDP screencast, CI on Windows/macOS/Linux).
- **Next**: GPUI go/no-go gate after 1.2, then 2.1.
- **Known gaps (spike)**: IME not wired, no selection/copy/search/scrollbar, macOS/Linux unbuilt until 1.2 CI, manual checks not yet run.
