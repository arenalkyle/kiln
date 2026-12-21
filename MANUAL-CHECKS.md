# Manual checks

Human-run checks the automated tests cannot cover. Run each item on every OS and record the result in the table at the end of its section (P = pass, F = fail with a note, - = not run).

## 1.1 Terminal spike

Setup: `cd spike && cargo run --release`. A window opens with one shell tab. Shortcuts: `Ctrl+Shift+T` new tab, `Ctrl+Shift+D` detach the active tab (main window), `Ctrl+Shift+R` re-dock (detached window). Buttons: "+", "Detach", "Re-dock". macOS and Linux need a Rust toolchain at least as new as `spike/rust-toolchain.toml` (rustup picks it up automatically).

1. **Trackpad pixel-smooth scroll.** In the shell run `1..300 | % { "line $_" }` (PowerShell) or `seq 1 300` (bash/zsh). Two-finger scroll up slowly on the trackpad. Pass: the text glides by sub-line amounts (no whole-line stepping or visible jumps), the top line is partly cut off while moving, and it settles on a clean line boundary at the top and bottom of history without bouncing past either end.
2. **Mouse wheel scroll.** Same output as item 1, notched wheel. Pass: each notch moves the view and it can reach both the first and last line.
3. **Scrollback stays put while streaming.** Run `yes` (macOS/Linux/Git Bash) or `while ($true) { "stream $(Get-Date -Format o)" }` (PowerShell). Scroll up about 100 lines and wait 10 seconds. Pass: the visible text does not move or flicker while new output keeps arriving. Scroll to the bottom: the view follows the output. Stop with `Ctrl+C`.
4. **Claude Code TUI renders.** Run `claude` in a tab. Pass: the interface draws with correct borders, colours and no stray characters; typing, `Enter`, arrows, `Esc` and `Ctrl+C` behave as in a native terminal.
5. **Claude Code wheel and click.** In the `claude` TUI with a long conversation, scroll the wheel and click a clickable element (for example a menu or option). Pass: the wheel scrolls the TUI content (not the Kiln scrollback behind it) and the click activates the item under the pointer. After quitting `claude`, the wheel scrolls Kiln's scrollback again.
6. **Resize.** Run `claude` or `htop`/`top`, then drag the window edge smaller and larger. Pass: the grid reflows to the new size within a frame or two, the TUI redraws correctly, and `stty size` (or `$Host.UI.RawUI.WindowSize`) matches the visible grid.
7. **Detach mid-stream and re-dock.** Start the stream from item 3 in tab 1, press `Ctrl+Shift+D` (or click "Detach"). Pass: a new window opens showing the same output continuing without a gap or restart, and the main window has no tab for it. Scroll up in the detached window, then press `Ctrl+Shift+R` (or "Re-dock"). Pass: the detached window closes, the tab returns to the main window, earlier output and scroll position are intact, the stream is still running. Also close a detached window with its title-bar X: the tab must re-dock instead of disappearing.
8. **CJK and emoji glyph width.** Run `echo "ABC 日本語 한국어 😀 👍🏽 é e$([char]0x301)"` (PowerShell) or `printf 'ABC 日本語 한국어 😀 👍🏽 e\xcc\x81\n'` (bash/zsh), then `printf '|%s|\n' 日本語` style alignment against a ruler line. Pass: wide characters occupy exactly two columns (the closing `|` stays aligned with ASCII rows), emoji are not clipped or overlapping the next character, and combining marks attach to their base character.
9. **Keyboard.** Type text, use `Ctrl+A`/`Ctrl+E` line editing, arrows, history (`Up`), `Tab` completion, `Backspace`, `Delete`, `Home`/`End`, `Ctrl+C`, and paste with `Ctrl+Shift+V`. Pass: all reach the shell as in a native terminal.

### 1.1 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Trackpad pixel-smooth scroll | | | |
| 2 Mouse wheel scroll | | | |
| 3 Scrollback stable while streaming | | | |
| 4 Claude Code TUI renders | | | |
| 5 Claude Code wheel and click | | | |
| 6 Resize | | | |
| 7 Detach mid-stream and re-dock | | | |
| 8 CJK and emoji glyph width | | | |
| 9 Keyboard | | | |
