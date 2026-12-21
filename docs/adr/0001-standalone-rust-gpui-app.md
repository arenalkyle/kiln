# Standalone Rust + GPUI desktop app, cross-platform

Kiln replaces the kyle-hub Obsidian plugin with a full rewrite: a standalone desktop app for Windows, macOS and Linux, written in Rust with a native GPUI interface (terminals via `alacritty_terminal`/`portable-pty`), opening a webview only for HTML content. Obsidian was used only to host kyle-hub, and the priority is speed, low memory and perfect terminal scrolling.

## Considered Options

- **Tauri 2 (Rust core, webview UI)**: easiest cards/markdown/HTML, but heavier memory on Windows (WebView2) and weaker xterm.js rendering on Linux (WebKitGTK). Fallback if the GPUI spike fails.
- **Go (Wails or Fyne/Gio)**: no mature native terminal emulator; Wails has the same webview trade-off as Tauri without Rust's terminal crates.
- **Electron**: fastest port, heaviest runtime.

## Consequences

- A go/no-go spike comes first: terminal with detach/re-dock and perfect scrolling (including Claude Code's TUI), a markdown card, an on-demand HTML webview, and a Playwright screencast, on all three OSes.
- Markdown folders stay the source of truth; one Rust core serves the app, the `kiln` CLI and the Claude Code hook binary.
