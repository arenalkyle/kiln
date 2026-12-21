# Kiln spike 1.1: GPUI terminal

Throwaway go/no-go spike (not part of the real workspace). A GPUI window with `alacritty_terminal` + `portable-pty` tabs, pixel-smooth scrolling, SGR mouse reporting, and tab detach / re-dock.

## Run

```
cd spike
cargo run --release              # window with a shell tab
cargo run -- --smoke             # headless-ish self-test, exits 0 on success
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

`--smoke` opens the window, writes `echo hi`, waits for `hi` in the grid, detaches and re-docks the tab programmatically, and checks the pty stayed alive, the window layout was right and earlier output survived. Shortcuts in the app: `Ctrl+Shift+T` new tab, `Ctrl+Shift+D` detach, `Ctrl+Shift+R` re-dock, `Ctrl+Shift+V` paste. Human checks live in `../MANUAL-CHECKS.md`.

## Layout

- `term.rs`: `TermModel` (alacritty `Term` + parser, no pty) and `TerminalHandle` (pty, reader thread, child, subscribers). Independent of any window.
- `workspace.rs`: window/tab model holding handles only; `detach` / `redock` never touch the pty.
- `scroll.rs`, `mouse.rs`, `keys.rs`, `colors.rs`, `snapshot.rs`: pure, unit-tested logic (pixel scroll accumulator, SGR/X10 mouse encoding, key encoding, colour resolution, grid to styled segments).
- `view.rs`, `app.rs`, `main.rs`: GPUI views (`TerminalView`, `WindowRoot`), window management and the smoke driver.

## Versions and why

- `gpui = 0.3.0` from crates.io (exact pin), plus its required companion `gpui_platform = 0.3.0` (since 0.3 the platform backends are split out and `gpui_platform::application()` starts the app). crates.io is usable, so no git rev pin.
- GPUI tracks the latest stable Rust: 0.3.0 does not compile on Rust 1.95 (uses `str::trim_prefix`, unstable there). `rust-toolchain.toml` pins 1.100.1; `rustup` installs it on first use.
- `alacritty_terminal = 0.26.0`, `portable-pty = 0.9.0`. Extra utility crates: `anyhow`, `flume`, `parking_lot`, `log`, `env_logger`.

## GPUI findings

Worked:
- crates.io release builds on Windows with no git patches; first build about 40 s. `canvas()` plus `ShapedLine::paint` and `paint_quad` was enough to draw a terminal grid; no custom `Element` impl needed.
- `ShapedLine` supports `force_width` with combining-mark handling (clearly aimed at terminals), so fixed-cell layout of narrow and wide (CJK) segments was easy.
- Moving state between windows is first-class: views are entities, a new window just creates a new view over the shared handle (there is an upstream `move_entity_between_windows` example). Smoke test detached and re-docked with the pty alive and output intact.
- Wheel/trackpad deltas arrive as `ScrollEvent` with `ScrollDelta::Pixels` (precise) or `Lines`, which maps directly onto the sub-line scroll model.
- Waking the UI from a std thread through a `flume` receiver awaited in `cx.spawn_in` worked without extra plumbing.

Hard / surprising:
- The API moves fast: `open_window` returns a `Task`, `AsyncApp::update` returns the value directly, `on_scroll_wheel` was renamed `on_scroll`/`ScrollEvent` and `ScrollWheelEvent` is deprecated. Expect to chase breaking changes at each release.
- Needs the newest stable Rust (see above), which raises the floor for CI and contributors.
- There is no terminal widget; everything (cell metrics, cursor, snapshotting under the term lock, clipping for the extra sub-line row) is hand-rolled. Cell height has to be derived from ascent/descent by hand.
- Key events give a GPUI key name plus optional `key_char`; mapping to xterm byte sequences (modifiers, app-cursor mode, AltGr) is entirely ours.
- Debug runs on Windows log `0x887A002D` (DXGI SDK component missing): the D3D11 debug layer (Graphics Tools optional feature) is not installed. Non-fatal, rendering works.

Risks for go/no-go:
- No IME/composition wiring done: CJK input needs `window.handle_input` + `EntityInputHandler` (the text-input example shows it) and was not attempted; input of composed text is unverified.
- Font fallback for CJK/emoji is left to the platform text system (DirectWrite/CoreText/fontconfig-via-cosmic-text); colour emoji and ZWJ sequences were not visually verified. Needs the manual checks on all three OSes.
- Linux (Wayland/X11) and macOS were not built or run here; Linux needs the usual system libs (xcb, xkbcommon, wayland, fontconfig) and the README recommends optional `[patch.crates-io]` entries for calloop/khronos-egl in application roots.
- No text selection/copy, hyperlinks, search or scrollbar in the spike. Scrollback is capped (20 000 lines): once full, a scrolled-up view cannot stay pinned because the oldest lines are discarded.
- Pixel smoothness and feel (trackpad inertia, frame pacing under `yes`) can only be judged by a human; the code path is correct per unit tests but unmeasured. Continuous redraw under heavy output relies on coalesced wake-ups and a shared mutex between the reader thread and paint.
- API instability and a small ecosystem (no ready terminal component; `gpui-component` not evaluated here) mean ongoing maintenance cost versus the Tauri fallback.
