# Phase 1 gate: keep GPUI

The Phase 1 spike passed the automated gate on Windows, macOS and Linux (CI run 50752291058): terminal render, resize, tab detach/re-dock with the pty and scrollback intact, markdown cards, on-demand `wry` HTML view, and CDP screencast with take-over click, all in the GUI smoke on every OS. We keep GPUI (ADR-0001) and do not switch to Tauri.

The early Linux failure (window never painted under Xvfb) was a spike bug, not a GPUI limit: `gpui_platform`'s `x11` and `wayland` features are opt-in, and without them GPUI silently runs headless. The app crate must enable both.

The human-judged checks in `MANUAL-CHECKS.md` (trackpad feel, Claude Code TUI feel, IME/CJK, emoji width) were not run; the owner delegated the decision, and they don't favour either option, since a Tauri build would need the same checks. They stay open and are revisited in 4.2 (scrolling regression tests).

## Considered Options

- **Switch to Tauri now**: the gate's literal fallback while Linux was unverified; dropped once the Linux smoke passed, and Tauri is the weaker option for the top goal (terminal scrolling via xterm.js on WebKitGTK).
- **Keep GPUI under a written waiver**: unnecessary once every automated criterion passed.

## Consequences

- Pinned to gpui/gpui_platform 0.3.0 and Rust 1.100.1. Version bumps are deliberate, one at a time.
- We own the terminal widget (cell metrics, cursor, key encoding, selection, search, scrollbar) and IME.
- HTML opens in a `wry`/`tao` helper process (same binary), not embedded in a Kiln tab.
- Switch trigger: a manual terminal check fails and can't be fixed in GPUI, or GPUI API churn blocks a release.
