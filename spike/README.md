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

## 1.2: cards, webview, screencast

Run: `cargo run --release -- --cards`, `--html <file>`, `--browser [url] [--headed]`, or use the "Cards", "Open HTML..." and "Browser" buttons in the tab strip. `KILN_CHROME=<path>` overrides browser discovery; `KILN_CHROME_NO_SANDBOX=1` adds `--no-sandbox` (needed on the Linux CI runners). `--smoke` now also renders the cards, streams a screencast, dispatches a click, kills the browser and opens an HTML file in the webview helper (skipping the browser part if none is installed).

- `md.rs`: pulldown-cmark to a small block model (`Heading`, `Paragraph`, `List`, `Code`, `Rule`; inline spans with bold/italic/code/link), plus `condense` for the Info card. Pure, unit-tested. `cards.rs` renders it (Decision card with Accept/Dismiss, Info card condensed with an expand toggle).
- `cdp.rs`: pure protocol helpers (DevToolsActivePort parsing, command/response/event JSON, screencast frame metadata, letterbox and coordinate scaling, mouse/wheel/key event builders). `browser.rs`: browser discovery (env or well-known Chrome/Edge/Chromium paths), launch with `--remote-debugging-port=0 --user-data-dir=<temp> --headless=new` (falls back to headed), a sync `tungstenite` websocket thread that creates a page target, attaches with a flattened session, `Page.startScreencast` (jpeg), acks each frame, decodes it to a GPUI `RenderImage` and keeps only the latest. `screencast.rs`: the panel view (paints the frame with `paint_image`, letterboxed; "Take over" forwards mouse, wheel and key input with coordinates scaled to the frame metadata).
- Browser lifetime: killed on panel close, view drop, and process exit (`kill_all`); on Windows the whole process tree is killed with `taskkill /T`.

### Webview approach: helper process

The webview lives in a separate window owned by a helper process: the same binary re-executed with `--webview-window <file>`, which runs a `tao` window plus `wry` webview on its own main thread. Chosen over a child webview inside the GPUI window because:

- Embedding needs a raw window handle from GPUI plus per-OS child-window plumbing, and on Linux `wry` only supports child webviews on X11 (GTK container required; nothing on Wayland), so it cannot be one code path on all three OSes.
- `tao`/`wry` want the main thread and their own event loop, which GPUI already owns (macOS forbids a second loop and `any_thread` is not available there).
- It is lazy by construction: nothing webview-related (WebView2, WebKit, GTK) is initialised in the GPUI process, and a crash or hang in a page cannot take Kiln down. Cost: no shared window chrome, and communication needs IPC if ever required (not needed for "open an HTML file").

### GPUI findings (1.2)

Worked:
- `StyledText::with_highlights` made inline markdown (bold, italic, code background, underlined links) easy; wrapping, lists and boxes came from plain `div()` flex layout. Cards took little code.
- `paint_image` plus `RenderImage` (BGRA, built from an `image::Frame`) paints decoded jpeg frames directly from a `canvas`; a flume wake-up from the CDP thread drives re-render exactly like the terminal.
- Mouse, wheel (`ScrollEvent`) and key events on an element give everything needed for take-over input; mapping to CDP is small (about 100 lines, tested).
- crates.io gpui builds on all three CI runners with no patches (Linux needs the apt packages listed in the workflow).

Hard / surprising:
- Key events give GPUI key names, not DOM `code`/`key`: our own table maps them to CDP `key`/`windowsVirtualKeyCode`. IME and dead keys are not handled (same gap as the terminal).
- No native webview embedding story (see above), so HTML in Kiln means a separate window; fine for the plan ("webview only for HTML") but it will not sit inside a tab.
- Linux needs the `x11`/`wayland` features on `gpui_platform` (otherwise it silently runs headless); the smoke passes under Xvfb.

## Gate assessment

Gate: pass all criteria on all three OSes, or switch to Tauri. Status below is from CI run results of this branch plus what only a human can judge.

| Criterion | Windows | macOS | Linux |
| --- | --- | --- | --- |
| Builds, fmt, clippy `-D warnings`, 43 unit tests | CI | CI | CI |
| Terminal: pty output in grid, resize, detach / re-dock with pty alive and scrollback intact (1.1 smoke) | CI + local | CI | CI (note) |
| Markdown cards render, expand toggle (smoke: window renders, state toggles) | CI + local | CI | CI (note) |
| Screencast: frame received and painted, click dispatched and page reacted, browser killed (smoke) | CI + local, no orphan processes after kill | CI | CI (note) |
| Webview opens an HTML file on demand (smoke, helper process loads page) | CI + local | CI | CI (note) |
| Pixel-smooth scrolling, Claude Code TUI, wheel/click, CJK/emoji width, keyboard (1.1 items 1-9) | manual | manual | manual |
| Card look, screencast smoothness, take-over typing, webview interactivity (1.2 items 1-10) | manual | manual | manual |

Note on Linux: build, fmt, clippy, the 43 unit tests and the full GUI smoke (terminal resize, `hi`/`moved` in the grid, detach and re-dock with pty alive, cards, screencast with click, webview) pass on `ubuntu-latest` under `xvfb-run` with Mesa lavapipe (Vulkan, llvmpipe). The earlier "view never laid out" failure was not a GPUI or Xvfb problem: `gpui_platform` has `default = ["multithreaded"]` and builds `gpui_platform_linux` with `default-features = false`, so the `x11` and `wayland` display backends are opt-in. Without them `select_backend` returns `None` and GPUI silently starts in headless mode (windows exist and draw one initial frame offscreen, but no X connection is made, so no Map/Expose events and no refresh loop). Fix: `gpui_platform = { version = "=0.3.0", features = ["x11", "wayland"] }` in `spike/Cargo.toml`. How it was isolated (branch `ci/linux-render`): a minimal `examples/hello.rs` painted its first frame under Xvfb but never a second one (animated variant, 1 paint of 30); Xvfb with Present/GLX, openbox, and Xephyr nested in Xvfb changed nothing; gdb showed the main thread idle in the calloop epoll; a CI-patched gpui/gpui_platform_linux with `eprintln` tracing showed `select_backend` saw `DISPLAY=:99` yet none of `register_sources`, `process_x11_events` or the refresh timer ever ran. After enabling the features, hello reaches 30 paints and the whole smoke passes. Real Linux desktop behaviour (X11 and Wayland compositors, trackpad, IME) is still a manual check, but the "GPUI cannot render on Linux" risk is retired.

Recommendation: proceed with GPUI conditionally. Every 1.2 mechanism (cards, CDP streaming and input, on-demand HTML view) works end to end on Windows and macOS CI runners with small, well-isolated code, and none of it is blocked by GPUI. What is not yet proven is (a) the human-judged items: trackpad smoothness, Claude Code TUI feel, IME/CJK composition and emoji, and (b) real Linux desktop behaviour. The price of staying is real: pinned to the newest stable Rust, a fast-moving API (renames between 0.2 and 0.3), hand-built terminal and text widgets, and no webview embedding. Tauri would give embedded webviews and a stable shell but would put the terminal and card rendering in a web view (xterm.js), which is the opposite trade. Run the manual checks on all three OSes (about one hour each); if the terminal items 1, 4, 5 and 8 pass on Windows and macOS and Linux renders at all on a real desktop, keep GPUI. Linux renders and passes the smoke on CI once the display features are enabled; confirm on a real Linux desktop as part of the manual pass.
