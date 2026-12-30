# Manual checks

Human-run checks the automated tests cannot cover. Run each item on every OS and record the result in the table at the end of its section (P = pass, F = fail with a note, - = not run).

## 1.1 Terminal spike

Since 4.2 several of these have automated stand-ins (see "Covered by automated tests" under 4.2); the manual run still matters for feel and for the real Claude Code TUI.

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

## 1.2 Cards, webview, screencast

Setup: `cd spike && cargo run --release`. The tab strip has buttons "Cards", "Browser" and "Open HTML...". CLI equivalents: `--cards`, `--browser [url]` (add `--headed` or `KILN_HEADED=1` for a visible browser), `--html <file>`. A Chromium-family browser is found via `KILN_CHROME` or the usual install paths per OS. Use a sample HTML file with a button, a text field and a scrolling body.

1. **Card rendering.** Click "Cards". Pass: a Decision card (title, body with bold, italic, inline code, a styled link, a bullet list and a numbered list, "Accept" and "Dismiss" buttons) and an Info card (heading, paragraph, fenced code block in a monospace box with a border, bullets, a rule) render without overlapping, clipped or unstyled text; wrapping follows the window width when you resize it.
2. **Decision buttons.** Click "Accept", then "Dismiss". Pass: the label "Last action: accepted/dismissed" updates and the terminal that started the app prints `decision card: ...`.
3. **Expand toggle.** On the Info card click "Show full text", then "Collapse". Pass: the condensed card (heading and first paragraph, no code block) grows to the full text and shrinks back; the button label switches between the two.
4. **HTML webview opens and is interactive.** Click "Open HTML..." (or run with `--html file.html`) and pick the sample file. Pass: a separate window opens with the page rendered; the button responds to clicks, the text field takes typing, the body scrolls with the wheel, and closing the window ends its process.
5. **Webview is lazy.** Before step 4, with only the main window open, check the process list (Task Manager / Activity Monitor / `ps`): there is no `msedgewebview2` (Windows), no `com.apple.WebKit.*` child of kiln (macOS), no `WebKitWebProcess` (Linux). Pass: none of those exist until "Open HTML..." is used.
6. **Screencast streams smoothly.** Click "Browser" (opens the demo page; or run `--browser https://example.com`). Pass: within a few seconds the page appears in the panel, scrolling a long page (take over, wheel) and a CSS animation (for example `--browser https://www.testufo.com`) look smooth with no tearing and no lag over about half a second; the footer frame counter keeps rising; the page keeps its aspect ratio (letterboxed) when you resize the window.
7. **Take-over input.** Click "Take over", then on the demo page click "Click me" and type in the input field. Pass: the page title changes to `clicked` (visible in the headed browser, or the button visibly reacts), typed characters, Backspace, Enter and arrow keys appear in the field, mouse hover effects follow the pointer, and the wheel scrolls the page. Click "Take over" again: input is no longer forwarded.
8. **Browser gone after close.** Note the browser pid in the panel footer, close the panel window (and, separately, quit the app with the main window X). Pass: no `chrome`/`msedge`/`chromium` process whose command line contains `kiln-spike-chrome` remains (Windows: `Get-CimInstance Win32_Process | ? CommandLine -match kiln-spike-chrome`; macOS/Linux: `pgrep -fl kiln-spike-chrome`), and the temp profile folder is gone or removable.
9. **Headed fallback.** Run `cargo run --release -- --browser --headed`. Pass: a visible browser window opens, and the panel streams it; closing the panel closes that window.
10. **Smoke.** `cargo run --release -- --smoke` exits 0 and prints `ok:` lines for cards, screencast frames, click, browser killed and webview.

### 1.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Card rendering | | | |
| 2 Decision buttons | | | |
| 3 Expand toggle | | | |
| 4 HTML webview interactive | | | |
| 5 Webview lazy | | | |
| 6 Screencast smooth | | | |
| 7 Take-over input | | | |
| 8 Browser gone after close | | | |
| 9 Headed fallback | | | |
| 10 Smoke | | | |

## 2.2 First-run and Settings

Run `cargo run -p kiln-app` with `KILN_CONFIG_DIR` pointing at an empty temp dir (so no real Settings are touched).

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Folder picker opens (Open existing, Create new parent, Settings Change...) and returns the chosen folder | | | |
| 2 "Open existing" on a folder with `.kiln/` opens it straight to the main screen | | | |
| 3 "Open existing" on a plain markdown folder offers "Make this a Workspace"; after init, existing files are byte-identical and only `.kiln/` plus empty layout folders were added | | | |
| 4 "Create new" with parent + name + prefix creates the Workspace; an existing target name shows an inline error | | | |
| 5 Restart: the saved Workspace opens directly; delete the folder and restart: first-run shows with a notice | | | |
| 6 Settings round-trip via UI: edit agent command, reviewer CLI, retention days, add/remove external prefix rows, Save, restart, values persist; invalid input (0 days, bad prefix, template without {id}) shows inline errors and does not save | | | |
| 7 `ctrl-,` (`cmd-,` on macOS) opens Settings from the main screen | | | |
| 8 Text inputs: typing, selection, copy/paste work; light/dark follows the system | | | |

## 3.2 CLI and index

Mostly automated. Spot-check once per OS with a throwaway Workspace (`KILN_CONFIG_DIR` and `KILN_DATA_DIR` set to temp folders):

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 `kiln workspace init ws`, `cd ws`, `kiln create "A"`, `kiln list`, `kiln ready --json` work from a subfolder of `ws` | | | |
| 2 Edit a Ticket file in an editor and save; `kiln show <ID>` shows the change | | | |
| 3 Copy `tickets/kiln-1.md` to `tickets/copy.md`, run `kiln list`: the copy is renumbered (new file name, `id`, comment) | | | |
| 4 Delete the `index/*.sqlite` file in the data folder; `kiln list` still works | | | |

## 4.1 Terminal panes and tabs

Run `cargo run -p kiln-app` with `KILN_CONFIG_DIR` and `KILN_DATA_DIR` pointing at empty temp dirs, open a throwaway Workspace, and use the terminal area on the main screen. Keys use `ctrl-shift` on Windows and Linux (plain `ctrl` stays with the shell) and `cmd` on macOS:

| Action | Windows / Linux | macOS |
| --- | --- | --- |
| New shell (in the focused terminal's folder) | `ctrl-shift-t` | `cmd-t` |
| Close tab | `ctrl-shift-w` | `cmd-w` |
| Close pane (and its tabs) | `ctrl-shift-q` | `cmd-shift-w` |
| Split right / split down | `ctrl-shift-d` / `ctrl-shift-e` | `cmd-d` / `cmd-shift-d` |
| Maximise the pane / bring the split back | `ctrl-shift-m` | `cmd-shift-m` |
| Focus pane left / right / up / down | `alt-shift-` arrows | `cmd-alt-` arrows |
| Next / previous tab | `ctrl-pagedown` / `ctrl-pageup` | `cmd-shift-]` / `cmd-shift-[` |
| Paste | `ctrl-shift-v` | `cmd-v` |

1. **Splits and dividers.** Split right and down several times (nested), then drag each divider. Pass: the divider follows the pointer, panes resize live, and the shell grids reflow (`stty size` or `$Host.UI.RawUI.WindowSize` matches the visible grid). A pane cannot be dragged smaller than a tenth of its split. Releasing the mouse outside the window ends the drag.
2. **Tabs.** Open 3 tabs in one pane. Pass: clicking a tab switches to it with its output intact, `x` closes only that tab, a tab whose shell exited (type `exit`) stays readable and is labelled `(exited N)` until closed, and closing the last tab of a split pane collapses the pane so its sibling fills the space. Closing the last tab overall leaves an empty pane with the "No terminals" message and the bar's **Shell** button still works.
3. **Keybindings.** Use every key in the table. Pass: each does what the table says, focus moves to the geometrically nearest pane for the arrow keys, the focused pane has the highlighted border, and ordinary shell keys (`ctrl-c`, `ctrl-d`, `ctrl-a`, `ctrl-l`, `alt-b`) still reach the shell.
4. **Nothing restored.** Split, open a few tabs and a Working Doc, quit and start again. Pass: one pane with one new shell, and the Working Doc tab again; no other terminal or split returns. A leftover `<data>/layouts/` folder is ignored.
5. **Claude Code TUI in a split pane.** In one pane of a two-pane split run `claude`. Pass: it draws correctly at the pane's size, resizing the divider redraws it, wheel and click go to the TUI while the pointer is over its pane, and the neighbouring shell keeps working and scrolling independently.
6. **Scrolling and mouse.** Repeat 1.1 items 1, 2 and 3 in a split pane (pixel-smooth scroll, wheel, scrollback stable while streaming) and switch tabs and back while `yes` streams: the scroll position of the streaming tab is kept.
7. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints the `smoke: all terminals closed, none remembered` line.

7. **Scrollbar in Claude.** In a shell print 200 lines, then run `claude` and hold a long conversation. Pass: both have a scrollbar that drags from the newest to the oldest line, and the wheel scrolls the same history.
8. **Relative scrollbar.** Turn **Claude scrollback** off in Settings, open a new terminal, run `claude` and `/tui fullscreen`. Pass: a thumb rests mid-gutter; dragging it up scrolls the transcript up and it springs back on release; a press above or below it moves a little.
9. **Shift+Enter.** In `claude`, type, press Shift+Enter, type: two lines, nothing sent. In a shell Shift+Enter runs the line.
10. **Status bar.** After one Claude reply the bar shows the limits with meters and reset times, context, model and cache time; narrowing the window drops the least important first and nothing overlaps.
11. **Copy and paste.** In a shell and in `claude`: drag, double-click and triple-click highlight text; Ctrl+C (Cmd+C) copies it and a second Ctrl+C interrupts; Ctrl+V pastes. Drag above the top of a shell with scrollback: the view follows and the copy holds the earlier lines. With Claude in full-screen, Shift+drag then Ctrl+C copies.
12. **Paste an image.** Take a screenshot, focus `claude`, press Ctrl+V (Cmd+V). Pass: the path of a file in Kiln's `pasted` folder, or an `[Image #1]` chip, appears.
13. **Multi-line paste.** Paste three lines into `claude`'s prompt. Pass: all three are in the prompt and nothing was sent.
14. **Editing keys and menu.** In `claude` and in a shell, Ctrl+Left/Right, Ctrl+Backspace and Ctrl+Delete act on words, Home/End move, Shift+Tab cycles Claude's mode, Tab completes. Right-click shows Copy and Paste at the pointer and a click elsewhere closes it.
15. **A run's own scrollback.** In a shell print 200 lines, run `claude` and hold a long conversation. Pass: scrolling to the top stops at Claude's own banner, with none of the shell's lines and no large blank gap.
16. **External editor.** In that conversation press Ctrl+G, save and close the editor. Pass: the conversation and its scrollback are as before, and typing continues on the right row.
17. **`/clear`.** Run `/clear`. Pass: the screen is redrawn cleanly and no shell text appears.
18. **Resume.** Exit, run `claude --resume` and pick the long conversation. Pass: its history is in the scrollback, without shell lines. Exit again.
19. **Ctrl+C twice.** Exit Claude with Ctrl+C twice. Pass: the shell's earlier lines and history are back, the resume hint and the prompt stand below them, and a command answers on the row under it.
20. **Claude's keys.** In a long `claude` conversation press Ctrl+O. Pass: the unfolded transcript opens; Ctrl+O again closes it. Scroll up and press Ctrl+O. Pass: the view goes to the bottom with the transcript open. Scroll up and press Ctrl+U. Pass: the view stays.
21. **Alt+Enter and Ctrl+Enter.** In `claude`, type, press Alt+Enter, type: two lines, nothing sent. While Claude works, queue a message with Enter and press Ctrl+Enter. Pass: the queued message is sent right away. In a shell Ctrl+Enter runs the line.

### 4.1 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Splits and dividers | | | |
| 2 Tabs | | | |
| 3 Keybindings | | | |
| 4 Nothing restored | | | |
| 5 Claude Code TUI in a split pane | | | |
| 6 Scrolling and mouse | | | |
| 7 Smoke | | | |

## 4.2 Multi-window: detach and re-dock

Setup as for 4.1. New keys (Windows/Linux, macOS): detach the active tab `ctrl-shift-o`, `cmd-shift-o`; re-dock the active tab to the main window `ctrl-shift-r`, `cmd-shift-r`. Buttons: "Detach" and a per-tab "detach" link; "Move to Main" / "Move to Window N" (one per other window) in every toolbar. Tabs cannot be dragged between OS windows: GPUI 0.3 drag-and-drop stays inside one window, so moving is by button or key only.

1. **Detach mid-stream.** In a tab run `yes` or the PowerShell stream from 1.1 item 3. Scroll up about 100 lines, then click "Detach". Pass: a second OS window opens with the same output continuing, no restart or gap; the main window no longer shows the tab; the scrolled-up text in the detached window does not move while output arrives; scrolling to the bottom follows the output; `Ctrl+C` still reaches the program.
2. **Re-dock with Move to Main and the key.** Detach two tabs, then use "Move to Main" on one and `ctrl-shift-r` / `cmd-shift-r` on the other. Pass: each returns to the main window's focused pane with its output and scroll position intact; an emptied detached window closes by itself.
3. **Re-dock via the title-bar X.** Detach a streaming tab and close its window with the title-bar X. Pass: the tab returns to the main window (never disappears), the program is still running, and earlier output is intact.
4. **Move between windows.** Detach tab A, then detach tab B (second detached window). In window 2 click "Move to Window 1". Pass: B joins A's window and window 2 closes. A detached window is a full terminal area: "Split right", "Split down", the pane keys and the tab "x" all work in it.
5. **Main window close quits.** With a detached window open, close the main window. Pass: the app quits, the detached window goes away, and shells end (check the process list).
6. **Multi-monitor.** With two displays: detach, drag the new window to the other display, resize it. Pass: it follows display scale changes without garbled text. After a restart there is one window.
7. **Scrollback cap.** Scroll to the very top of a terminal that has hit its 20 000 line cap and keep it streaming. Pass: no crash or freeze; the view stays pinned at the oldest retained line (content shifts as the oldest lines are dropped, which is expected at the cap), and wheel scrolling down works again.
8. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints the `smoke: re-docked via window close` line. The smoke closes the window through the same function as the title-bar X handler (`TerminalArea::window_closed`) and then removes the OS window; only a human can click the real X, hence item 3.

### Covered by automated tests

| 1.1 item | Automated stand-in | Still manual |
| --- | --- | --- |
| 1 Trackpad pixel-smooth scroll | `scroll_regression` (core): fractional trackpad-like deltas give monotonic offsets, exact line totals, reversal retraces | how it looks (sub-line glide, no bounce) |
| 2 Mouse wheel scroll | `scroll_regression`: whole-line wheel steps reach both ends of history | - |
| 3 Scrollback stable while streaming | `scroll_regression`: viewport top line fixed across 20 000 streamed lines; behaviour at the cap defined; `--smoke` repeats it in a detached window | feel under a real `yes` stream |
| 5 Claude Code wheel and click | `scroll_regression`: alt screen plus mouse mode gives SGR wheel reports and no scrollback move; leaving the alt screen restores the position | the real `claude` TUI and clicks |
| 7 Detach mid-stream and re-dock | `kiln-core` windows model tests (random operation sequences keep every terminal in exactly one tab) and `--smoke` (detach, stream, re-dock via the close path) | the real title-bar X, other OS window managers (item 3 above) |

### 4.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Detach mid-stream | | | |
| 2 Re-dock with Move to Main and the key | | | |
| 3 Re-dock via the title-bar X | | | |
| 4 Move between windows | | | |
| 5 Main window close quits | | | |
| 6 Multi-monitor | | | |
| 7 Scrollback cap | | | |
| 8 Smoke | | | |

## 5.1 Sessions and the hook

Setup: `cargo build --workspace` (so `kiln-hook` sits next to `kiln-desktop`), then `cargo run -p kiln-app`. A Workspace is open, `claude` is installed and logged in. In Settings add an External prefix (for example `UX`, URL `https://example.test/{id}`) and note `~/.claude/settings.json` (size and modification time) before starting.

1. **Real Claude Code records events.** Click **Claude** in the Session bar. Ask `claude` something that runs a tool (for example "list the files here"), then `/exit`. In a shell run `kiln session list` and `kiln session show <id>`. Pass: the tab was titled "Scratch"; the Session is `ended`; the summary lists `session_start`, `user_prompt`, `pre_tool`/`post_tool` for the tool, `stop` and `session_end`; `kiln session events <id>` shows them in order; no "skipped" lines.
2. **User settings untouched.** Compare `~/.claude/settings.json` with the note from setup. Pass: unchanged (the hooks come from `<local app data>/agent/claude-settings.json` through `--settings`). Running `claude` in another terminal outside Kiln records nothing new in `<local app data>/events/`.
3. **Ticket Session.** Create a Ticket (`kiln create "try it"`), press **Start Session** on it. Pass: the tab shows the Ticket ID and a number; `kiln session show <id>` shows the `ticket` binding.
4. **External ticket from a branch.** In a git repository on a branch named like `feature/ux-692-login`, start Kiln from a Workspace whose root is inside that repository (or open a Session from it), start a Scratch Session and send any prompt without an ID. Pass: `kiln session show <id>` shows binding `external` with ID `UX-692` and the URL from the template. Repeat on a branch without an ID and with a prompt "fix UX-5": binding `UX-5` (the prompt wins).
5. **Exit without SessionEnd.** Start a Session and close its tab with the tab's close button while `claude` is running. Pass: the Session ends (`terminal exited`) within a few seconds.
6. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints `smoke: Session <id> ended, bound to UX-12 (4 events)`.

### 5.1 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Real Claude Code records events | | | |
| 2 User settings untouched | | | |
| 3 Ticket Session | | | |
| 4 External ticket from a branch | | | |
| 5 Exit without SessionEnd | | | |
| 6 Smoke | | | |

## 5.2 Primer, drift cards and stale Sessions

Setup: `cargo build --workspace`, then `cargo run -p kiln-app`. A Workspace is open, `claude` is installed and logged in, and it has two Tickets (`kiln create "first"`, `kiln create "second"`). Optionally put `scripts/deploy.md` in the Workspace with `description: Ship to staging` in its frontmatter.

1. **Primer reaches Claude Code.** Press **Start Session** on the first Ticket. In the Claude Code TUI ask "What Ticket are you working on? Which Scripts exist?". Pass: it names the Ticket (ID and title), mentions the Script if you made one, and `<local app data>/primers/<session id>.md` exists. Run `/clear`: the Primer is injected again (the hook runs at every `SessionStart`).
2. **Scratch and External Primers.** Start a Scratch Session and ask what it knows: it should say it is a Scratch Session. Start another Scratch Session whose first prompt is `look at UX-5` with a `UX` prefix in Settings: after the Session binds, the tab title changes from "Scratch" to `UX-5` within a few seconds.
3. **Drift card from a prompt.** In the first Ticket's Session type `now please work on kiln-2`. Pass: within a few seconds the status bar shows a "1 decision" chip; clicking it lists "Is Session <n> now working on kiln-2?" with three buttons; the agent was not interrupted. Type another prompt naming kiln-2: still one card.
4. **Resolve.** Choose "Switch this Session to kiln-2" and send it: the card folds to the answer, the tab title becomes `kiln-2`, `kiln session show <id>` shows the `ticket` binding `kiln-2`. Repeat with a new Session and choose "Keep ...": mention the other Ticket again, no new card. Repeat with "New Ticket discovered ...": `kiln list` shows a new Ticket whose title is the prompt's first line and whose `discovered_from` is the first Ticket; the tab shows the new ID.
5. **CLI.** `kiln cards list`, `kiln cards show <id>`, `kiln cards resolve <id> keep` agree with the app (`--json` too).
6. **Drift from a command and a branch.** In a Ticket Session make Claude run `kiln comment kiln-2 "x"`: a drift card appears. In a repository, switch to a branch like `feature/kiln-2-x` while a Ticket Session on kiln-1 runs, then let the agent finish a turn: a card appears after that turn.
7. **Stale Sessions.** Start a Session, then kill the Kiln process from the task manager (not the tab). Start Kiln again and run `kiln session list`. Pass: the old Session is `ended` with reason `stale`.
8. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints `smoke: Primer printed at SessionStart; drift card raised and resolved, Session <id> rebound to kiln-2`.
9. **Real Claude (automated, opt-in).** `KILN_REAL_CLAUDE=1 cargo test -p kiln-hook --test real_claude -- --nocapture` prints a reply containing the Ticket ID.

### 5.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Primer reaches Claude Code | | | |
| 2 Scratch and External Primers | | | |
| 3 Drift card from a prompt | | | |
| 4 Resolve | | | |
| 5 CLI | | | |
| 6 Drift from a command and a branch | | | |
| 7 Stale Sessions | | | |
| 8 Smoke | | | |
| 9 Real Claude | | | |

## 6.1 Ticket sidebar

Setup: `cargo build --workspace`, then `cargo run -p kiln-app`. Keys: `Ctrl+Shift+B` (macOS `Cmd+B`) shows or hides the sidebar, `Ctrl+Shift+N` (`Cmd+N`) focuses quick-create, `Ctrl+Shift+L` (`Cmd+Shift+F`) focuses the filter. In the list: Up/Down move, Enter opens the detail, Esc goes back.

1. **List feel with 2,000 Tickets.** Make a Workspace with 2,000 Tickets (for example a shell loop around `kiln create`, or copy generated files into `tickets/` and let the watcher pick them up). Open the sidebar. Pass: it opens without a visible stall, scrolling with the wheel and by holding Down stays smooth, typing in the filter updates the list without lag, and memory stays modest. Creating a Ticket while the list is scrolled keeps the new row selected and in view.
2. **Groups.** With a mix of states: Ready (Not Started, nothing unfinished blocks it), In Progress, Blocked (collapsed by default, each row says "by <blocker>"), Done (only Tickets closed within the retention days; "show all (+n)" reveals the rest, "recent only" hides them again). Finishing a blocker moves the Ticket from Blocked to Ready within a second or two. A child shows indented under its parent when both are in the same group.
3. **Keyboard.** `Ctrl+Shift+L`, type, Enter: the first match is selected and the list has focus. Up/Down move the selection (it scrolls into view), Enter opens the detail, Esc returns to the list. Esc in an input also returns to the list. Note whether Up/Down also work from inside the filter or quick-create input (they are not expected to).
4. **Quick-create tokens.** `Ctrl+Shift+N`, type `Fix login #auth !high`, Enter: a Ticket "Fix login" with label `auth` and priority `high`; the new row is selected and the input is empty. `!urgent`, `!medium` and `!low` work; `!bogus` and a lone `#` stay in the title. With a Ticket selected, Shift+Enter creates a child (`<id>.1`); with nothing selected it shows "Select a ticket..." and creates nothing. Open the file in an editor: unknown frontmatter keys and the body of other Tickets are untouched.
5. **Detail and close reason.** Open a Ticket. Edit the title and press Enter: the file changes. Click "In Progress": the row moves groups. Click "Done": a one-line reason input appears; Enter (or "Close ticket") sets Done with `closed` and `close_reason` in the file, Cancel leaves the state. Moving back from Done clears both. Add and remove labels, change priority, add a comment (author `user`): only those lines change in the file (`git diff` on a Workspace under git). Blocks, blocked by, parent, children and found-from IDs are clickable and open that Ticket.
6. **Start Session.** In a detail, click "Start Session": a tab opens with the agent bound to that Ticket and, within a couple of seconds, the Ticket's row shows a green dot (and the detail lists the Session with its start time). The dot goes away after the agent exits.
7. **Open in editor per OS.** "Open in editor" opens the Ticket file with the default application: Windows (`cmd /C start`), macOS (`open`), Linux (`xdg-open`; with no handler installed the detail shows an error instead of crashing).
8. **External edit refresh.** With a detail open, edit that file in another editor (change the state, add a comment): the detail follows within about a second. Start typing a new title in the detail (do not press Enter), then change the title in the file: your text stays and "Title changed on disk" appears; Enter saves yours.
9. **Layout.** Drag the divider to resize, hide the sidebar with the key and the "Tickets" button, restart: width and collapsed state are remembered (`ui.json`). Light and dark system themes both read well.
10. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints `smoke: sidebar groups Ready 1, Blocked 1 (by kiln-2), Done 1` and `smoke: running-Session dot shown on <id>`.

### 6.1 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 List feel with 2,000 Tickets | | | |
| 2 Groups | | | |
| 3 Keyboard | | | |
| 4 Quick-create tokens | | | |
| 5 Detail and close reason | | | |
| 6 Start Session | | | |
| 7 Open in editor per OS | | | |
| 8 External edit refresh | | | |
| 9 Layout | | | |
| 10 Smoke | | | |

## 6.2 Header chips, Working Doc, External ticket stubs

Setup: `cargo build --workspace`, then `cargo run -p kiln-app` with a Workspace that has a few Tickets, an `external_prefixes` row (for example `UX` with `https://linear.example/issue/{id}`) in Settings, and the `claude` command (or any agent command) available.

1. **Chips click-through.** Start Sessions from two Tickets and one Scratch (**Claude** in the Session bar). A chip per running Session appears in a bar under the toolbar, with the ID (or "Scratch") and a short title. Click each chip: that Session's tab is selected and focused (detach one tab to a window and click its chip from the main window: the tab is selected in its window). Click "more": state, repo, worktree and branch show; run the agent in a linked git worktree (`git worktree add`) and check the worktree name appears. "Open ticket" opens the Ticket's detail in the sidebar (and shows the sidebar when hidden). Chips disappear when the agent exits.
2. **Viewer look.** From a chip or the ticket detail, "Create Working Doc": a tab "<id> doc" opens beside the terminals with the title as a heading. Write headings, emphasis, inline code, bullet, numbered and task lists, a fenced code block, a block quote, a table and an image link in an editor: the viewer follows within about a second and reads well in light and dark themes. The tab survives a restart.
3. **Inline edit feel.** Click a paragraph, heading or list item: an editor opens with the source text; Ctrl+Enter or Save writes it, Esc or Cancel leaves the file alone. Click a `[ ]` box: it toggles at once. Check `git diff` on the file: only the touched line changes (also for a CRLF file). Edit the file in another program while the editor is open: the viewer reloads and says the edit was discarded. Links open in the system browser; clicking a link does not start an edit.
4. **Open in editor.** The viewer's "Open in editor" opens the file with the default application (Windows, macOS, Linux).
5. **HTML webview per OS.** Put a `doc.html` (and no `doc.md`) next to a Ticket: "Working Doc" opens a separate window with the page (Windows: WebView2; macOS: WKWebView; Linux: WebKitGTK). Closing the window ends the helper process (Task Manager, Activity Monitor or `ps`). With a `doc.md` too, the markdown wins.
6. **URL Working Doc.** Add `working_doc: https://example.com/spec` to a Ticket: "Working Doc" opens the system browser; no tab is added. A relative path (`working_doc: notes/spec.md`) opens that file.
7. **External stub.** Start a Scratch Session and prompt "look at UX-12": the chip becomes "UX-12" and `external/UX-12.md` appears with the URL from Settings. Edit the stub (add a `title:` and notes): the chip shows the title within a few seconds; the next Session on UX-12 leaves your text alone. "Open stub" opens it in the default editor; "Create Working Doc" makes `external/UX-12/doc.md`.
8. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints the lines from `smoke: External ticket stub` to `smoke: webview helper loaded the HTML doc and exited`.

### 6.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Chips click-through | | | |
| 2 Viewer look | | | |
| 3 Inline edit feel | | | |
| 4 Open in editor | | | |
| 5 HTML webview per OS | | | |
| 6 URL Working Doc | | | |
| 7 External stub | | | |
| 8 Smoke | | | |

## 7.1 Git snapshots and diffs

Setup: `cargo build --workspace`, `cargo run -p kiln-app` with a Workspace whose folder is inside a git repository (or set the new tab folder so Sessions start in one), and the `claude` command (or any agent command). Put `target\debug` on PATH or use `cargo run -p kiln-cli --`.

1. **Big-repo snapshot time.** In the largest repository you work in, run `KILN_SNAPSHOT_TIMING_REPO=<repo> cargo test -p kiln-core --test git -- --ignored --nocapture` and note the "cold" and "warm" times (this repository, about 130 files: roughly 0.15 to 0.2 s on Windows). Then start a Ticket Session there from the sidebar: the UI stays responsive while the snapshot runs and the tab opens when it is done. A second start within a minute should be noticeably faster. Check `git status` and `git stash list` before and after: both unchanged, and `git branch -a` shows no `kiln` entries (`git for-each-ref refs/kiln` shows the refs).
2. **Diff after a Session.** Let the agent edit one file and create one. End the Session (exit the agent). Within a few seconds `kiln session list` shows it ended and `kiln diff <session>` lists one `M` and one `A` with line counts; `kiln diff <session> --patch <file>` prints the patch. `kiln diff <session>` while a Session is still running says "so far" (live). A Session whose answer changed nothing prints "0 file(s) changed". In a folder outside git it prints "not a git repo".
3. **Whole-Ticket diff.** Run two Sessions on one Ticket in the same repository, one after the other; `kiln diff --ticket <id>` shows both Sessions' changes in one list. Run one in another repository: a second entry.
4. **Hand-made worktree.** `git worktree add ../wt -b wt`, then run an agent Session there (let the agent `cd` or start Kiln on a Workspace inside it). Pass: its diff lists the changes made in that worktree only.
5. **Prune.** `kiln git prune --older-than 0` removes the refs of ended Sessions (`git for-each-ref refs/kiln` is empty for them); `kiln diff <session>` then says there is no snapshot.
6. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints `smoke: Session diff shows 1 M and 1 A`.

### 7.1 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Big-repo snapshot time | | | |
| 2 Diff after a Session | | | |
| 3 Whole-Ticket diff | | | |
| 4 Hand-made worktree | | | |
| 5 Prune | | | |
| 6 Smoke | | | |

## 7.2 Diff panel, diff view, file activity

Setup: as for 7.1, with a Ticket that has at least two Sessions in a repository (one ended, one running or just ended) where the agent read, edited and created files. Keys: `Ctrl+Shift+G` (macOS `Cmd+Shift+G`) shows or hides the diff panel; the toolbar "Diff" button does the same.

1. **Panel follows focus.** Open the panel. Focus a Session tab of Ticket A: the panel names A, lists its Sessions newest first (state dot, start time, short ID, "N files" or "empty diff") and a "Whole ticket" row, and selects the focused Session. Focus Session tab of Ticket B: the panel switches. Focus a plain shell tab or a Working Doc tab: the panel shows the Ticket open in the sidebar's detail (or "Nothing selected" when none). Click "Whole ticket": the file list shows every repository's files. A Scratch Session shows only itself. Pass: no flicker, no stale Ticket after switching tabs.
2. **Width and state persist.** Drag the divider left of the panel (width stays between 200 and 640), hide the panel, restart Kiln: the panel comes back with the same state and width. Delete `ui.json` and restart: the panel is hidden at its default width; the ticket sidebar is unaffected either way.
3. **Live diff.** With a running Session editing files, select it: the header says "so far (live)"; the file list grows within about five seconds without the UI stalling, and "Refresh" updates it at once. After the Session ends the "so far" label disappears and the list is final.
4. **Diff readability.** Click a modified file: a tab opens beside the terminals with old and new line numbers, green added and red removed lines, hunk headers and a muted "N unchanged lines (expand)" row for long unchanged stretches. Click it: the lines appear. Check light and dark themes, long lines (clipped, no layout break), tabs, and a file without a final newline ("No newline at end of file"). A renamed file shows `old -> new`; a binary file shows "binary file changed (size a -> b)". Clicking the same file again selects the existing tab.
5. **Big patch scroll.** Generate a patch of at least 10,000 changed lines (for example reformat a large file), open its diff tab and drag the scrollbar, hold Page Down and use the wheel. Pass: scrolling stays smooth and the window never freezes while the patch loads.
6. **Open file.** In a diff tab click "Open file": a source file opens in the system editor; a markdown file inside the Workspace opens in the Working Doc viewer; a file deleted by the Session shows "no longer exists" in the tab.
7. **File activity click-through.** In the panel's "Files" tab: the list shows each touched file with read and edit counts (R2 E1) and the last time; "In order" shows every step in time order, repeated steps merged with a count, searches and commands as text rows, sub-agent rows dimmed. Click an edited or created file: its diff tab opens (live for a running Session). Click a file that was only read: it opens in the editor (or the viewer for markdown in the Workspace). `kiln activity <session>` and `--by-file` list the same steps.
8. **Restart.** Open two diff tabs and restart: both diff tabs return and show their patches (a pruned Session shows why it has no diff).
9. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints `smoke: activity view-model shows Read a.txt, Edited b.txt, Created c.txt, Searched`, `smoke: diff tab for b.txt has 1 hunk with the edit` and `smoke: the diff tab is remembered`.

### 7.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Panel follows focus | | | |
| 2 Width and state persist | | | |
| 3 Live diff | | | |
| 4 Diff readability | | | |
| 5 Big patch scroll | | | |
| 6 Open file | | | |
| 7 Activity click-through | | | |
| 8 Restart | | | |
| 9 Smoke | | | |

## 8.1 Cards panel and session results

Setup: a Workspace with a Ticket whose Working Doc (`tickets/<id>/doc.md`) has a few lines of your own text, a real Claude Code Session on it (Settings agent command `claude`), and a second Ticket to mention in a prompt so a drift card appears.

1. **Cards are on by default.** Settings "Cards for finished Sessions" is on, and the Ticket detail shows "Result cards" checked. Uncheck the box and run a short Session to its end: no Info card appears. Quit and restart Kiln: it is still unchecked (`ticket_prefs.json` in the data folder). Check it again. Pass: no card while unchecked, setting persists.
2. **Result card.** With the toggle on, run a Session that edits one file and ends (`/exit`). Within about five seconds there is one more info card (the status bar's card button opens it). The card is titled with the first line of the agent's last message, shows the rest of it and a facts line with `1 file +N -M`, and has the buttons "Got it", "Open diff", "Attach to Working Doc", "Save as page" and "Show Session". A Session that changed nothing shows the agent's last message and a facts line saying `no code changes`. Pass: the file and the message match the terminal.
3. **Panel behaviour.** The panel sits above the chip it was opened from, scrolls with many cards, lists Decisions before Info (newest first), and the All / Decisions / Info buttons filter. Open a Ticket in the sidebar: "Only <id>" appears and narrows the list. "Show resolved" lists dismissed and attached cards dimmed. Click in a terminal: the popover stays open until you click the badge or press Esc inside it. Pass: it never covers the toolbar buttons, and a closed popover never blocks typing in a terminal.
4. **Keyboard.** Open the panel: the first card has the focus ring. Tab moves between cards and buttons, Enter on a focused card picks a Decision's first option or dismisses an Info card (never attaches), Enter on a focused button presses it, Esc closes "Show full" first, then the popover.
5. **Expand.** "Show full" shows the whole message inline (lists, code and links render as in the Working Doc viewer); "Show less" condenses it again. A Decision card (drift) shows its body up to eight lines.
6. **Decision card.** Mention the second Ticket in a prompt: a Decision card with three options appears at the top. Resolve it from the panel: the Session's chip and tab follow the choice (`rebind`) or stay (`keep`); the card disappears from the open list.
7. **Attach.** Click "Attach to Working Doc" on a result card, then open the Working Doc: your own text is untouched and a `## Result: Session <id> (<date time>)` section with the full message and the facts line follows after one blank line. Attach a second Session's result: a second section follows. In the diff panel select an ended Session and press "Attach result": same section, or "already in" when it is there. Pass: no byte before the new section changed (check with `git diff` on a tracked Workspace). Try a Ticket whose `working_doc` is a `.html` file or a URL: the section lands in `results.md` beside it and the notice names it.
8. **Open.** "Open" on a card of a running Session selects its tab; on another card opens the Ticket in the sidebar.
9. **CLI.** `kiln ticket prefs <id> --result-cards on`, `kiln cards list --kind info --ticket <id>`, `kiln session result <session>`, `kiln session attach <session>` behave as in `docs/CLI.md`. A Scratch Session gets a card too while Settings "Cards for finished Sessions" is on, and its card has no "Attach".
10. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints `smoke: result Info card and drift Decision card listed` and `smoke: drift card resolved from the panel; result attached to doc.md, original bytes intact`.

### 8.1 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Cards on by default | | | |
| 2 Result card | | | |
| 3 Panel behaviour | | | |
| 4 Keyboard | | | |
| 5 Expand | | | |
| 6 Decision card | | | |
| 7 Attach | | | |
| 8 Open | | | |
| 9 CLI | | | |
| 10 Smoke | | | |

## 8.2 Ticker

Setup: a Workspace with a Ticket and a real Claude Code Session on it (Settings agent command `claude`), a second Kiln window (detach a tab), and a trackpad.

1. **Strip height and readability.** The Ticker is one thin strip (about 32 px) along the bottom of each window, beside the terminals, never over them. Text is readable in light and dark themes; the strip is absent while there is nothing to show (no Session, no open card, no usage). Pass: no clipping, terminals keep their size when it appears.
2. **No running chips.** Start a Session and let it work: no chip appears for it (the Session bar shows it). Pass: the strip holds only Needs you, decisions, info, Tickets awaiting and usage.
3. **Needs you.** Make Claude Code ask for permission (e.g. a `Bash` command not on the allow list). Within about five seconds the strip leads with an accent-filled `Needs you · <ID>` chip that pulses; nothing opens by itself. Click it: the panel lists the message and a **Session N** button that focuses the terminal. Approve in the terminal: the chip goes. Pass: the chip never stays after the agent moved on.
4. **Chips and panel.** An open Decision card shows `N decision(s)`, open Info cards `N info`; with Tickets on, `N Ticket(s) awaiting`. A new item pulses its chip once (no sound). Click a chip: the panel grows up out of it, and collapses back on a second click or Esc, with the keyboard back in the terminal.
5. **Usage.** Usage is last (percentages, or `today <tokens> - 7d <tokens>`; see 19.2) and updates after the agent answers (within a poll or two). Compare with `kiln usage` (same text as its first line). Restart Kiln: the numbers are there at once (`usage.json`).
6. **Horizontal scroll.** Narrow the window so that the chips overflow. Two-finger swipe left and right scrolls the strip; a vertical wheel or vertical swipe scrolls it sideways too; dragging with the mouse scrolls it. The strip never scrolls by itself. A drag that ends over an item does not click it. Pass: smooth, no jumps, no effect on terminals.
7. **Click-through.** Chips show a hand cursor and highlight on hover; the usage item does not.
8. **Smoke.** `cargo run -p kiln-app -- --smoke` exits 0 and prints `smoke: Ticker shows the Session first as needing you`, `smoke: Ticker cleared the wait after PostToolUse` and `smoke: the decisions chip opened the card panel on the Decisions`.

### 8.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Strip height and readability | | | |
| 2 Running Session | | | |
| 3 Needs you | | | |
| 4 Badges | | | |
| 5 Usage | | | |
| 6 Horizontal scroll | | | |
| 7 Click-through | | | |
| 8 Smoke | | | |

## 9.1 Reviewer runner

Neither CLI was available when this was built; defaults come from their docs, tests use a fake reviewer. Set Settings Reviewer CLI, make a Session with a small change, then run `kiln review <session>` and the diff panel's Review button.

1. **Codex CLI.** Review finishes within the timeout; background terminal shows output; findings appear as Decision cards (accept/dismiss). If a flag is rejected, fix `reviewer_command` in Settings.
2. **Copilot CLI.** Same; flags are from the official command reference (`--deny-tool`/`--allow-tool` take `Kind(argument)`, kinds `read`, `write`, `shell`, `url`, `memory`; argument omitted = all). Not run for real: confirm the CLI accepts them, the prompt file is read despite `--deny-tool=shell`, and a write attempt is denied. Unconfirmed: whether a bare `--deny-tool=url` also blocks shell-based URL access (the docs list `--deny-url` as the URL rule; add `--deny-url=*` via `reviewer_command` if not).
3. **Cancel.** Close the review terminal mid-run: the review ends as "failed: cancelled", and no `codex`/`copilot` process (or its children) is left running (check Task Manager / `ps`).
4. **Read-only.** The reviewer changed no file in the repository.
5. **Re-run.** Reviewing again does not duplicate open finding cards.
6. **Timeout.** Set `review_timeout_secs` to 5: the reviewer process tree is gone and a "Review timeout" Info card appears.
7. **Spaces.** A Workspace/repo path with spaces works.

### 9.1 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Codex | | | |
| 2 Copilot | | | |
| 3 Cancel | | | |
| 4 Read-only | | | |
| 5 Re-run | | | |
| 6 Timeout | | | |
| 7 Spaces | | | |

## 9.2 Accept and dismiss

Needs a real Claude Code Session (Settings agent command `claude`) with a reviewed diff: run Review in the diff panel (or `kiln review <session>`), then click the decisions chip. Tests use a fake agent; the real TUI is unchecked.

1. **Idle.** The agent has finished its turn and sits at its prompt. Accept a finding: within about 3 s the finding appears in Claude Code's input as one pasted block (not typed key by key, no stray escape characters) and is submitted; the card says "Sent to the agent". Claude Code starts a turn on it.
2. **Mid-turn.** Give the agent a long task, then Accept while it works: nothing is typed; the card says "the agent is working; sent when it is idle" with Send now. It is sent after the turn ends (or immediately with Send now, as a queued message; check that does not disturb the running turn).
3. **Permission prompt.** Make the agent ask for a permission (for example a shell command), then Accept: nothing is typed, the prompt is not answered or dismissed, the card says "waits at a permission prompt; not sent" and has no Send now. After you answer the prompt, the finding is sent.
4. **Several.** Accept three findings quickly (and double-click one): one paste with the three numbered, in order, each once.
5. **Dismiss.** Dismiss a finding: nothing reaches the terminal; run Review again: it does not return (unless it is now more severe).
6. **Ended / closed.** Close the Session's tab (or `/exit`), then Accept: nothing is written anywhere (check a plain shell tab too), the card says why and Cancel send removes it. `kiln cards deliveries --json` agrees.

7. **Late permission prompt.** Make the agent run a command that needs permission and click Send now the moment the prompt appears (before its notification shows in the Ticker): nothing is typed and the prompt stays unanswered; the card says a tool call may be waiting at a permission prompt and offers no Send now. Run two tool calls in parallel (a prompt for one) to check the same. After denying a tool, the finding is sent once the turn ends or you send a prompt.
8. **Draft.** With the agent idle, type half a sentence in Claude Code's input (do not press Enter), then Accept a finding: nothing is pasted; the card says "you have unsent text in the terminal" with "Send after my text". Press Enter on your text: the finding follows when the agent is idle. Repeat with a `/model` menu open. Then check the opposite: let the agent ask for a permission and answer it with `1`/`y`/arrows+Enter, and answer an agent question; once the turn ends, a newly accepted finding must be sent without waiting (no "unsent text" label). Typing a draft while the prompt is up, or before the prompt appeared, must still hold it. Moving the mouse, clicking or scrolling the terminal, and focusing another window must not by themselves delay a delivery. Typing and erasing then "Send after my text" pastes after your (empty) input.

### 9.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Idle | | | |
| 2 Mid-turn | | | |
| 3 Permission prompt | | | |
| 4 Several | | | |
| 5 Dismiss | | | |
| 6 Ended / closed | | | |
| 7 Late permission prompt | | | |
| 8 Draft | | | |

## 12.1 Session browser

Needs Claude Code, Node and an installed Chrome or Edge. Add `playwright_mcp_command = "npx @playwright/mcp@latest"` to `settings.toml` (`npx` downloads the package on first use).

1. Start a Claude Session. In it, `/mcp` lists `playwright` as connected. Ask it to open a page and report the title. Pass: it works, no browser window appears, and `claude mcp list` outside Kiln is unchanged.
2. Start a second Session: each has its own `browser/<session id>` folder and port.
3. Close a Session's tab; then quit Kiln with one running; then end Kiln from Task Manager with one running. Pass each time: no browser process mentions `Kiln` in its `--user-data-dir`, and `<local app data>/browser/` is empty a few seconds later.

## 9B.2 Motion

1. Open a Ticket, a header chip's chevron, the Cards popover and a first-run step: each is uncovered in place, and the chip details and the close reason collapse back.
2. Quick-create a Ticket, change its priority, attach a result: the element pulses once.
3. Drag the sidebar divider, the diff divider and the Ticker past their limits: they stretch and spring back. Trackpad-scroll the Ticket detail, a document and Settings past the end: they bounce.
4. Turn on the OS "reduce motion" setting: everything jumps to its end state.

## 11.2 Scripts

The smoke run covers raising, showing and saving a Script card; these need a person and a real `claude`.

1. **Card from real work.** In a Session, have the agent run one long multi-line command, then end the Session. Pass: a "Save as a Script" Decision card appears; the whole command is readable on it (wrapped, scrollable, no ellipsis), and there is no file in `scripts/` yet.
2. **Save and reuse.** Click "Save Script", start a new Session and ask the agent what Scripts exist. Pass: the file in `scripts/` matches the card; the agent knows of it (Primer, `.claude/skills/kiln-scripts/SKILL.md`).
3. **CLI confirmation.** With another open Script card, run `kiln cards resolve <card> save` in your own terminal. Pass: it prints the command and asks; `n` saves nothing, `y` saves.

### 11.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Card from real work | | | |
| 2 Save and reuse | | | |
| 3 CLI confirmation | | | |

## 12.2 Screencast panel

Set Playwright MCP command in Settings (`npx @playwright/mcp@latest`), start a Claude Session and have the agent open a page, then right click its Session bar entry and choose Browser (no such item before a page is open).

1. **Watch.** Ask the agent to open a site and click through it. Pass: the panel follows, including a new tab the agent opens; the terminal stays usable.
2. **Take over.** Click "Take over" and use a login form: type (including shifted symbols and AltGr characters), Tab, Enter, Backspace, select all, paste, double-click, drag to select, scroll. Pass: the page reacts as in a browser.
3. **No leaks.** While taken over, click the terminal and type. Pass: nothing appears in the page; app shortcuts (split, new tab) still work; no modifier is stuck in the page.
4. **Lifecycle.** Switch tabs and back, detach the tab, close the panel and reopen it, then end the Session. Pass: the picture resumes each time; after the end it says the browser closed; no browser process is left.
5. **Cost.** Leave the panel open on an animated page. Pass: the app stays responsive and memory does not grow.
6. **IME/CJK** in a page field (composition is not forwarded yet; paste works).

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Watch | | | |
| 2 Take over | | | |
| 3 No leaks | | | |
| 4 Lifecycle | | | |
| 5 Cost | | | |

## 13.2 Installed app and first run

1. **Windows, Start menu and desktop shortcuts.** Install, start each way, and from the installer's "Start Kiln": no console window appears, not even a flash. Task Manager shows `kiln-desktop.exe` after the launcher has gone.
2. **Windows, direct start.** Double-click `kiln-desktop.exe`: a console may flash, then closes; Kiln stays running.
3. **Windows, no pop-ups.** Start a Session, open a diff, run Review, open an HTML Working Doc, "Open in editor", turn on the Session browser: no console window at any step.
4. **macOS.** The Gatekeeper steps in README.md work on a freshly downloaded `.dmg`.
5. **macOS and Linux, desktop launch.** Start from Finder / the app menu with `claude` installed by a shell profile (for example nvm or `~/.local/bin`): Start Session finds it.

### 13.2 Results

| Item | Windows | macOS | Linux |
| --- | --- | --- | --- |
| 1 Shortcuts | | n/a | n/a |
| 2 Direct start | | n/a | n/a |
| 3 No pop-ups | | n/a | n/a |
| 4 Gatekeeper | n/a | | n/a |
| 5 PATH | n/a | | |

## 14.2 Session bar

1. **Bar and folders.** `cd` into a subfolder in a shell, then click **Claude**. Pass: a new numbered terminal types `claude` and it starts in that subfolder; `/exit` leaves the shell and removes the chip. Right-click **Shell**, "Choose folder..." opens the system picker and the shell starts there. Numbers in a detached window continue the count, and clicking one brings its terminal to that window when hidden.
2. **Start box key.** With `claude` running in a terminal, press `Ctrl+Shift+K` (macOS `Cmd+Shift+K`). Pass: the start box opens for Claude with the keyboard in its filter, nothing reaches Claude, no terminal starts, and `Esc` gives the keyboard back to the terminal.
3. **Title bar right click (Windows).** Right-click the empty title bar. Pass: only Kiln's bar list shows, not the system menu over it.
## 17.2 Diff sidebar

1. Have `claude` edit files in two repositories, and change a third from a shell tab. Open **Diff** with the `claude` terminal focused. Pass: one group for each of the two, none for the third; a further change in either shows within a few seconds.
2. Click a file, then click it again. Pass: it unfolds in place, the sidebar widens, and it folds back.
3. On a branch with several commits, click one, then shift-click another. Pass: the range is highlighted and the files match it.
4. On a branch with an open pull request (and `gh` signed in). Pass: the commit list is measured against the pull request's base.
5. With a Reviewer CLI chosen, press **Review** on a repository. Pass: findings arrive as cards; with `none` chosen there is no button.

## 16.1 Tickets setting

1. In a Workspace with Tickets and no setting yet, start Kiln. Pass: no Tickets button, sidebar, Ticket chips or Ticket cards; the Ticket shortcuts do nothing.
2. Turn on **Show Tickets** in Settings and save. Pass: the sidebar appears beside the Session bar with Todo (Ready and Blocked badges), In Progress and Done, each collapsible.
3. With a Ticket Session running, turn it off and on again. Pass: its chip and tab read Scratch, then the Ticket ID again; the Ticket files are unchanged.
## 18.2 Opening files

1. **Terminal paths.** Print paths (a compiler error `src\x.rs:12:5`, an absolute path, a quoted one with spaces, one long enough to wrap), hold Ctrl (Cmd) over each. Pass: only existing files are underlined, the underline follows the whole path, and a click opens a File tab with the cursor on the line, scrolled into view.
2. **Mouse programs.** In a TUI that reads the mouse (Claude Code, `htop`, `vim` with `set mouse=a`). Pass: plain clicks behave as before; Ctrl+click opens only on an underlined path.
3. **Quick-open.** `Ctrl+P` at a shell prompt, type, choose with the arrows, Enter; Esc returns the keyboard to the terminal; `Ctrl+P` twice recalls history; in `vim` or `less` `Ctrl+P` reaches the program and `Ctrl+Shift+P` opens the panel. Also in a detached window, and outside a repository.
4. **Working Doc.** "Open as file" and a relative link in the doc each open a File tab.
## 15.1 Dragging tabs

The "Detach", "Split" and "Move to" buttons named in 4.2 are gone; use the drag or the keys.

1. **Split and grid.** With two or more tabs, drag one to the right edge of the pane, then another to the bottom edge of a half. Pass: a highlight shows where it will land, the panes split there, and dividers resize them.
2. **Move.** Drag an entry from the Session bar to the middle of another pane. Pass: it shows there; a pane left empty closes. There is no tab strip or header above any pane.
3. **Out and back.** Drag a streaming, scrolled-up terminal tab outside the window. Pass: a new window opens near the pointer, the text does not move and the program keeps running. Drag it back onto an edge of the main window. Pass: the highlight shows in the main window, it splits there, and the empty window closes.
4. **File tabs.** Repeat 1 to 3 with a File, document and diff tab; unsaved edits survive the moves.
5. **Cancel.** Release a tab over the sidebar or the Session bar. Pass: nothing changes and no highlight stays.
6. **Displays.** With two displays at different scales (Windows) and on macOS and X11, repeat 3 across displays. On Wayland, pass: release outside opens a new window; closing it re-docks. Dragging back into another window is not possible there (GPUI 0.3.0 gives no window positions and only drags files between windows).
7. **Numbers and lone window.** Drag a Session number onto a pane edge: it splits there. Drag the only tab of a detached window to an empty part of the desktop: the window moves there, same size, program still running (not on Wayland).
8. **Divider limits.** Drag a divider far past either end. Pass: it stretches a little with resistance and springs back on release.

## 15.2 Launch and terminal header

1. **Empty launch.** Quit with terminals open and start again. Pass: the last Workspace, no terminal, an empty pane that says how to start; `Ctrl+Shift+T` (`Cmd+T`) starts a shell without clicking first.
2. **Window.** Move and resize the window, restart: same size and place. Maximise, restart: maximised, and restoring gives the earlier size. Repeat on a second display, then unplug it and start. Pass: the window opens wholly visible on the remaining display. Check mixed scales on Windows and a second display on macOS; on Wayland only the size returns.

- [ ] **macOS second display.** Place the window off-centre on a second display (try one above or left of the primary, with a different resolution), quit and start. Pass: same display, same place, no offset. Unplug that display and start: wholly visible on the primary. (The fix is from reading GPUI's source; not yet run on a Mac.)
3. **Sidebars and tabs.** Open both sidebars, set widths, open a File tab and (Tickets on) a Working Doc, restart. Pass: all return. Delete the file behind a tab, restart: that tab is absent.
4. **Bar names.** `cd` into another folder in PowerShell, cmd, bash and zsh. Pass: the entry's name follows within a few seconds, long names are cut short, and the hover text has the full title.
5. **Bar at volume.** Open a dozen tabs, terminals and files, in two windows. Pass: the list scrolls, every tab is reachable from either window, the `x` and middle click close, and a file with unsaved changes asks first.

## 19.2 Usage and activity feed

- [ ] **Own statusline.** With a `statusLine` in `~/.claude/settings.json`, start Claude from Kiln. Pass: it looks as it does outside Kiln (on Windows also with `padding`), and the settings file is unchanged.
- [ ] **Percentages.** On a Pro or Max plan, after the first answer the usage chip reads `5h N% - 7d N%`, matching `/usage`; `kiln usage` prints the same first line.
- [ ] **Estimate.** Without plan limits (API key, or before any report) the chip reads today and 7d tokens with `~$` amounts and `est.`.
- [ ] **Activity log.** While Claude works nothing covers the terminal. The Activity button opens the log at the bottom right; it leaves 8 s after the last step or hover, on Esc, a second press or another terminal. A shell Session has no button.

## Notifications

Needs the installed app (on Windows the installer registers the sender) and a signed-in Claude Code 2.1.295 or later.

- [ ] **Needs you.** Start Claude from Kiln, give it a task that asks for permission, switch to another program. Pass: one notification with the Session number and folder, no prompt or file text; none while that pane is focused.
- [ ] **Typed claude.** Type `claude` in a shell pane and repeat, focusing the other pane of a split instead. Pass: the same.
- [ ] **Finished.** A short task with Kiln in the background. Pass: one "finished" notification and no second one a minute later.
- [ ] **Click.** Click a notification with Kiln behind another window, and again with it minimised. Pass (Windows, Linux): Kiln comes forward on that Session. macOS: Kiln comes forward. On Windows and Wayland the taskbar may only flash.
- [ ] **Switches.** Turn each Settings switch off. Pass: that kind stops.
- [ ] **macOS.** Pass: macOS asks or lists Kiln under Notifications, and a notification appears from the installed `Kiln.app`.
- [ ] **Hide form and another window.** On a warning's pop-up open "Don't show this again", type in the pattern, then switch to another program and back by keyboard. Note whether the form is still open with what you typed and where the keyboard is; pass: the pop-up has not left while the form is open.
- [ ] **Inbox tab drawing.** Open the card panel's **Inbox** tab with a warning, a long error and a limit, in both themes and in a narrow window. Pass: each entry's text is readable to its end, nothing overlaps, and **Seen** and **Mark all seen** can be pressed.

## Sounds and the idle alert

- [ ] **Play buttons.** Settings, **Play** beside each sound (Windows, macOS, Linux). Pass: three different short chimes, the finished one quietest.
- [ ] **Permission sound.** With Claude Code 2.1.295 or later, give Claude a task that asks permission, once while watching the terminal and once with Kiln behind another window. Pass: the chime comes as the prompt appears (no six-second wait), once, with no second system sound from the notification.
- [ ] **Idle mark.** Set the idle alert to 1 minute and leave a Claude Session alone. Pass: after a minute its Session bar entry shows a steady muted clock (no red, no blinking), one notification and one chime, none repeated; a shell entry gets no mark. Sending a message stops it. After `/clear` nothing is raised until a message is sent.
- [ ] **Sleep.** Put the computer to sleep past the time. Pass: one alert on wake.

## P4.5.2 Answers to a real Claude

1. In a Claude Session ask: "raise a test decision with kiln decide, then stop". Click an option on the card while Claude is idle. Pass: the answer arrives as one message ("Answer to your question ..."), once, and Claude reacts to it.
2. Repeat, answering while Claude is mid-turn. Pass: the card says why it is not sent yet; it is sent when the turn ends.
3. Repeat, then `/exit` Claude before answering. Pass: nothing is typed into the shell; the card says why.

## P4.6.2 Answering Decision cards

1. **Real Session.** Have Claude raise a card with `kiln decide`. Choose a row, add a note, send. Pass: the agent gets one message with the label and the note once it is idle, and nothing is typed while a permission prompt is up.
2. **Keys and text.** Type `1`, `l` and Enter in the text box. Pass: they are just text, and nothing reaches the terminal. Esc goes back to the card.
3. **Fold and look.** Press `L`, open **Put aside**, **Bring back**. Pass: the status bar count follows, and the answered card's pulse and fold look right in both themes.

## No code comments

1. **Turn it on for Kiln.** Settings, **No code comments**, **Add repository…**, pick a worktree of the Kiln repository, **Save**. Pass: the main checkout is listed, and a Session started afterwards, asked "what do your instructions say about code comments?", names it.
2. **Outside git.** Add a folder that is in no repository. Pass: it is refused with the reason under the list.

## 24.2 Restore last Sessions

- [ ] Have a real Claude conversation in one pane and a shell in a split beside it, quit Kiln, start it: one line offers both and nothing opens. Restore: same split and folders, and the conversation is there.
- [ ] The same after ending the Kiln process from Task Manager.
- [ ] With a large, hour-old conversation, check whether Claude Code asks how to resume. While it asks, answer a card of that Ticket: nothing is typed into the terminal, and the card says it is sent after your first message.
- [ ] Choose…, leave one item out, restore. Close the line in another run: it does not come back.
- [ ] Keyboard: Tab reaches the buttons and check boxes, Enter and Space press them.

## 23.2 Session cards

- [ ] With three real Claude Sessions working, each card says what it does and what it needs without opening its terminal.
- [ ] The card matches the terminal: asked, why, plan, permission and finished.
- [ ] Keyboard: Tab reaches the cards and their buttons, Enter and Space open and press them, Esc closes the panel.
- [ ] "Session card" in the menu of a Session bar entry opens the panel beside it, and choosing it again closes it.

## 29.1 Exact copy

1. **Copy while Claude works.** In `claude`, while it is working, select a line that stays still and one that gets repainted. The first copies letter for letter. The second loses its highlight and shows "Selection kept"; Ctrl+C (Cmd+C) copies what was selected without interrupting, and the next Ctrl+C interrupts.
2. **Wrapped lines and wide characters.** In each shell (on Windows also `cmd` and PowerShell), print a line longer than the window that holds accents, CJK, an emoji with a skin tone and a tab, and put a CJK character where it does not fit on the first row. Copy it and paste into an editor: one line, the same letters (a shell or ConPTY may itself turn the tab into spaces). Do it again after changing the window width.

## 29.2 Exact paste

The round-trip tests (`crates/core/tests/terminal_paste.rs`) show that a program reads exactly what was pasted. Wrong letters seen after that come from the program.

1. **Claude Code.** In `claude`, paste lines with accents, CJK, an emoji with a skin tone and box drawing, then a paste of several hundred lines. Send it and ask Claude to repeat it. If the input box shows other letters but Claude repeats the right ones, it is Claude Code's screen drawing; do the same in another terminal to compare. Kiln changes nothing for it.
2. **Large paste.** Paste 1 MB into a shell running `cat > file`, type right after it, and check that the window stays responsive, the file holds the whole text and the typing comes last.

## 32.1 One Kiln per data folder

1. **Second start.** With Kiln open, minimised or behind another window, start it again from the Start menu, a taskbar pin, `kiln-desktop` itself and a terminal (macOS: the binary; Linux: menu and terminal). Pass: one Kiln process, its window in front (Wayland may only mark it); the second exits 0.
2. **Raising on Linux.** On X11 and on Wayland (GNOME and KDE), start a second Kiln while the first is minimised, behind another window and on another workspace. Pass: the first comes to the front, or where the desktop forbids that, its entry is marked. Note which.
3. **After a crash.** End the Kiln process from the task manager and start it again. Pass: it opens at once.

## 32.2 Kiln without a window

On Windows, macOS, X11 and Wayland. That GPUI goes on without a window was read in its source only.

- [ ] With a real Claude in mid-turn, a detached window and a split, close the main window. Pass: every window goes, one notification says how many Sessions keep running, and the turn goes on (the permission notification or finished chime still comes).
- [ ] Get the window back by a second start, again by clicking a notification (Windows, Linux) and by the Dock icon (macOS). Pass: in front, same windows, splits, numbers and scrollback; typing works.
- [ ] Left closed for over 10 minutes, the turn finishes and an accepted finding is still delivered. After every Claude and command has ended, the Kiln process is gone.
- [ ] `Cmd+Q` / `Ctrl+Shift+Alt+Q` / Settings "Quit Kiln", also from a detached window, asks while Claude works and ends everything.

## 31.1 Keep awake

List what keeps the computer awake with `powercfg /requests` (Windows, as administrator), `pmset -g assertions` (macOS) or `systemd-inhibit --list` (Linux).

- [ ] While a real Claude Session works, Kiln is listed (`caffeinate` on macOS). The screen still turns off.
- [ ] 30 s after the turn ends it is gone. It is not listed for an idle Claude, a Claude that waits for permission, or `npm run dev` in a shell.
- [ ] With "Keep the computer awake while Claude works" off it is never listed. Quitting or killing Kiln while Claude works removes it at once.

## 36.1 Paste a screenshot

Do each on Windows and one other system.

1. **Claude Code.** Take a screenshot (on Windows both `Win+Shift+S` and `PrintScreen`), paste it into `claude` and ask what it shows. Pass: it describes it. Note whether it attaches the path by itself (`[Image #1]`) or reads the file, and whether it asks for permission to read outside the project. If it asks, only the `pasted` folder is to be added to `permissions.additionalDirectories`.
2. **Shells.** Paste a screenshot into PowerShell, `cmd` and a POSIX shell. Pass: one path, quoted when it needs to be, nothing run.
3. **Typing meanwhile.** Paste a full-screen screenshot and type at once. Pass: what you typed follows the path.
4. **Text beside a picture.** Copy cells in a spreadsheet and paste. Pass: the text. On Linux under X11 the picture may win: GPUI reads it first there.

## 36.2 Drop a file on a terminal

Do each from Explorer (Windows), Finder (macOS) and one Linux file manager.

1. **One file.** Drag a file with a space in its name onto a `claude` terminal. Pass: its path, quoted, appears in the prompt with a space after it; nothing is sent; the pane's accent border shows while the file is over it and goes after the drop; the terminal takes the focus.
2. **Several files.** Drag three files onto a PowerShell (or `cmd`, or a POSIX shell) terminal. Pass: all three paths, each quoted by that shell's rules, a space between and after.
3. **Split panes.** Split the window, drop a file on the right pane. Pass: it lands in the right pane's terminal and not the left one's.
4. **Other panes.** Drop a file on a File tab, a diff and a document. Pass: nothing happens.
5. **Tab drag.** Drag a terminal tab onto a pane. Pass: it moves as before.
6. **Copied files.** Copy files in the file manager, focus a terminal, press `Ctrl+V` (`Cmd+V`). Pass: their paths, as for a drop.

## 37.1 Terminal text size

1. **All at once.** Open several terminals: split panes, a hidden tab, a detached window, and a running `claude`. Scroll one up into its scrollback. In Settings raise the size to 18 and save. Pass: every visible terminal changes at once (a hidden tab when shown), Claude redraws cleanly, the scrolled terminal stays near the same lines, and text outside terminals is unchanged.
2. **Pointer.** At 9 and at 28, select text, click a file path and use the wheel. Pass: each lands on the cell under the pointer.
3. **Hand edit.** With Kiln closed set `terminal_font_size = 200` in `settings.toml` and start it. Pass: no error, terminals and Settings show 28.

## 41.2 Mermaid diagrams

Do on Windows, macOS and Linux, with the network off. In a markdown file put:

````
```mermaid
flowchart LR
  app --> core
  cli --> core
```

```mermaid
sequenceDiagram
  Agent->>Kiln: hook event
  Kiln-->>User: card
```
````

1. **Show.** Open it in a File tab and press **Show diagram** on each. Pass: a window "Kiln: Diagram" shows the drawing; closing it ends its process and its `kiln-diagram-*.html` in the temporary folder is gone.
2. **Working Doc.** The same button in a Working Doc, in the dark and the light theme. Pass: the diagram follows the theme, and the click starts no edit.
3. **Error.** Change one block to `flowchart LR` followed by `a --`. Pass: the window shows Mermaid's message.
4. **Links.** Add `click app "https://example.com"` to the flowchart and click the node. Pass: nothing opens and the window stays on the diagram.

## 37.2 Find in a terminal

1. In a terminal with long output, `Ctrl+Shift+F` (`Cmd+F`): the bar appears at the top right and the terminal does not resize. `Ctrl+F` alone still reaches the program.
2. Type a word far up: the newest match is strong, `Enter` goes up, `Shift+Enter` down, the buttons do the same. `Esc` leaves the view there and typing goes to the program.
3. While Claude streams with the bar open, the current match stays and the view does not jump. In `vim` or `less` the bar says "this screen only".

## 48.1 Settings page

1. **Look and feel.** Open Settings (`ctrl-,`). Pass: the sections are at the left, the footer stays while the page scrolls, the scroll stretches and springs back at both ends, and a window narrower than 820 px puts the sections in a row on top.
2. **Keyboard.** Type part of a setting's name, Tab to it, change it, `ctrl-s` (`cmd-s`). Pass: the focus is always visible and the change is saved.

## 45.1 Status bar

1. Resume a real Claude Session and send nothing for 2 minutes. Pass: its Session bar entry shows only the clock, and the status bar shows no "Needs you" chip and no "Tickets awaiting" for it.

## 57.1 Repository and agent-ready

- [ ] In a Ticket detail, the agent-ready switch and the repository picker look and move like the rest of the detail view, also with a narrow sidebar and long folder paths.

## 53.1 Pull request cards

In a throwaway repository on GitHub, with `gh` signed in and a card made for one of its pull requests (from Phase 58.2 on, Kiln makes them):

- `kiln cards resolve <card> merge` merges with the repository's merge method, and the branch is still there.
- Push a commit to another open pull request, then `merge` its card: nothing is merged and the card shows the new head.
- `discard` closes the pull request and keeps the branch.

## 53.2 Pull request card look

1. Look at the CI screenshots `card-pr`, `card-pr-light` and the other `card-*` ones (both themes): the tag, the facts line, the buttons.
2. On a real pull request card with before and after pictures: a click grows them in place; pointing at Chat or Discard says what it does.
3. `C` on a card of an ended Session: it resumes in a pane beside the focused one, the panel stays, the card says "In conversation". `M`, `M` merges.

## Dictation and IME in a terminal

1. In PowerShell and in Claude, press `Win+H` (macOS: the dictation key) and say a sentence. Pass: it appears once, and nothing runs or submits until you press Enter.
2. Type fast, for a few lines. Pass: no letter is doubled or lost. Then Enter, Backspace, Ctrl+C, `ß` or another letter of your layout, a dead key followed by a letter (`^` then `e`) and then more letters, and an AltGr character: each arrives once, and only the letter after the dead key has the accent.
3. With a Japanese IME, in Claude and in PowerShell, compose a word, commit it, then compose another and press `Esc` until it is gone. Pass: the unfinished text is underlined at the cursor, the candidate window is beside it, the committed word arrives once and the cancelled one not at all.
4. macOS: hold a letter key at a shell prompt. Pass: it repeats. Linux: repeat 2 with a compose key.
5. Linux, on X11 and on Wayland, with a dead-key layout: at a shell prompt, press a dead key and a letter (dead acute then `e`), then a dead key and `Enter`. Pass: `é` arrives once, `Enter` runs the line once, and no underlined text stays at the cursor.

## Line keys

1. In Claude, type two lines (`Shift+Enter` between them). `Alt+Left` and `Alt+Right` (macOS `Cmd+Left`, `Cmd+Right`) go to the start and end of the line the cursor is on; `Ctrl+Left` and `Ctrl+Right` (macOS `Option`) move by word.
2. The same at a PowerShell, `cmd` and bash prompt. macOS and Linux: also in zsh, which was not tried while building.
3. In `vim`, `Ctrl+Left` moves by word and `Alt+Left` does not jump to the start of the line. `Alt+Shift+arrows` (macOS `Cmd+Alt+arrows`) still move between panes.

## Delete to the start of the line

1. On a Mac, in a live Claude Code prompt, type a line and press `Cmd+Backspace` with the cursor at the end. Pass: the text from the cursor back to the start of the line goes, the rest of the prompt stays, and Claude's prompt does not beep or show a stray character.
2. On Windows and on Linux, the same prompt with `Ctrl+Shift+Backspace`. Pass: the same result. `Ctrl+Backspace` still deletes one word.
3. At a PowerShell, `cmd`, bash and zsh prompt, `Ctrl+Backspace` still deletes a word; `Cmd+Backspace` sends nothing on macOS, and `Ctrl+Shift+Backspace` in a Windows or Linux shell deletes a word.

## 51.1 Claude accounts

Needs the Accounts page of 51.2 and a second real Claude login.

1. **Two at once (Windows and macOS).** Add a second account and sign in. Start a Session in each. Pass: `/status` in each names its own account, both answer, and signing one out leaves the other signed in (on macOS this shows that the keychain keeps one entry per config folder).
2. **Shared.** In both, `/skills`, `/agents`, `/plugin` and `/mcp` list the same, and both follow the same `CLAUDE.md`.
3. **Installed Kiln (Windows).** Start Kiln from the installer's "Start Kiln" box and repeat 2.
4. **Sign-in without a console.** Sign in from the page, not a terminal. Pass: the browser opens and the row shows the email.

## 51.2 Accounts section

Needs a second real Claude login.

1. **Cancel.** Add account, then Cancel while the browser is open. Pass: no new row, and nothing under `accounts` in Kiln's local data folder.
2. **Sign in again** on the second account. Pass: the row shows the email again, and `/status` in a new Session of it agrees.
3. **Remove.** With a Session of the account running, Remove is off. After it ends, remove. Pass: the row and its folder are gone, and your own `claude` is still signed in with its skills in place (on macOS also: no keychain entry for that folder is left).
4. **Sign out your own login (Windows, macOS and Linux; unverified).** Copy the file list of `~/.claude`, then remove the main account with the sign-out. Pass: `claude` in a terminal outside Kiln asks to sign in; no file of `~/.claude` is gone apart from the credentials file; on macOS, note which keychain entry is left. Add it again: the sign-in works and your settings and conversations are there.
5. **The screens without your own login (Windows, macOS and Linux; unverified).** With a further account added, remove the main account: the question names what is lost, the start box lists and marks the further account, and `+ Add account` asks Main account or New account. Remove the further one too: the section shows only `+ Add account`, and Start in the start box opens that step; Cancel, then open the box again: the typed text is still there.

## 45.2 Narrow Session bar

- [ ] With several Sessions in two or three folders, the bar is narrow, the folder names are readable and each badge is easy to tell apart on both themes.
- [ ] Right click an entry, and use the menu key and Shift+F10 on a focused one: the menu opens beside it, also for the lowest entry of a full bar.

## 49.1 Theme and shell

- [ ] With Theme on System, switch the OS between light and dark: Kiln follows without a restart.
- [ ] Pick a shell other than the default, save, and open a new terminal: it runs that shell.

## 49.2 Shortcuts

- [ ] Settings, Shortcuts: change a key with your keyboard layout (also a punctuation key with `Shift`), save, and it works at once in a terminal; on macOS also one with `Option`.

## 46.2 Ctrl+number

- [ ] With three Sessions, `Ctrl+2` (macOS `Cmd+2`) goes to Session 2 from Claude and from a shell, also when it is in a detached window, which comes to the front with the keyboard.
- [ ] `Ctrl+Shift+J` (macOS `Cmd+Shift+J`) from a terminal reaches the bar; `Tab`, `Enter` and `Shift+F10` work there and `Esc` returns to the terminal.

## 47.1 The prompt stays while you scroll up

1. In a Claude Session, ask for a long answer. While it streams, scroll up with the wheel. Pass: the prompt box and what is under it stay at the bottom above a thin line, and the text you are reading does not move by a pixel.
2. Still scrolled up, type, move with the arrow keys, add a line with `Shift+Enter` and paste. Pass: all of it shows in the pinned box, the cursor with it, and the view does not move.
3. `Enter` sends and the view goes to the bottom. Scrolled up with an empty prompt, `Esc` goes to the bottom too; with text in the prompt it does not.
4. Scrolled up, let Claude ask a permission or a question. Pass: the bottom comes into view.
5. In the pinned rows, drag to select: the selection stays below the line. A drag that starts above it stays above it.
6. With a Japanese IME, compose while scrolled up. Pass: the unfinished text and its window are at the pinned cursor.
7. In plan mode, let Claude finish a plan, and scroll up before it asks to approve it. Pass: the bottom comes into view. No recording covers this dialog.

## 47.2 Ctrl+click moves the cursor

Use `Cmd+click` on macOS.

1. In a Claude Session, type a prompt of three lines (`Shift+Enter`), one long enough to wrap. `Ctrl+click` characters on every row, above and below the cursor. Pass: the cursor lands on the character clicked, and nothing is typed.
2. Do the same with Japanese or Chinese text, an emoji in the line, and in shell mode (`!`). Pass: it lands on the character, or nothing happens.
3. Paste more than a few lines, so the prompt shows a pasted-text placeholder. A click on the placeholder's row does nothing; a click on another row lands.
4. With `/vim` on, try both insert and normal mode. Pass: as in check 1, and the mode does not change.
5. `Ctrl+click` a path of an existing file typed into the prompt. Pass: the file opens and the cursor stays.
6. Scroll up and `Ctrl+click` in the pinned prompt. Pass: the cursor moves and the view does not.
7. If no click in the prompt does anything, check whether the terminal cursor shows in Claude's prompt or only a highlighted cell. Kiln needs the terminal cursor (`CLAUDE_CODE_ACCESSIBILITY=1` keeps it); report which you see.

## 57.2 Ghost run

- [ ] With the Ticket detail of an allowed Ticket open, change its repository folder in Settings and save: the agent-ready switch follows without reopening.
- [ ] Raise the agent-ready card for the open Ticket and answer yes: the switch turns on.

No way to start a Ghost from the app or `kiln` yet; its trial comes with 58.1.

## 61.2 Retro scores

- [ ] Set `on = true` under `[retro]` in settings.toml, then run `kiln retro run <session>` on ten real ended Sessions, small and large. Pass: each score feels comparable to the others, the sentence says what the usage went on, and the findings are worth doing.
- [ ] Open the records in `.kiln/retro/`. Pass: no prompt, output, secret or path outside the repository is in them.

## 62.2 Retro in the app

Try in a throwaway Workspace; it makes real Haiku calls.

- [ ] Switch the retro on in Settings and leave Kiln running after a Session ends. Pass: within 5 minutes it appears in the card panel's **Retro** tab.
- [ ] Switch on the outside switch, run `claude` outside Kiln, wait 30 minutes. Pass: one record appears, and none for older conversations.
- [ ] Press **Retro** on a small ended Session's card.

## 63.1 Phone server and pairing

Needs Tailscale on the PC and a phone in the same tailnet, with MagicDNS and HTTPS certificates on. None of this has been run against a real tailnet.

- [ ] Windows, signed in as a user who is not an administrator: **Run it** under Settings > Phone succeeds. If it does not, note the message shown and whether the copied command works in a terminal.
- [ ] With HTTPS certificates off for the tailnet, **Run it** ends within 20 s and shows what Tailscale said, with the link to switch them on.
- [ ] `tailscale serve status` afterwards shows one new entry. With another `serve` entry on 443 made first, that entry is unchanged and Kiln takes 8443.
- [ ] `tailscale funnel` on for the port: Settings says so (after **Check again**), offers no pairing, and the phone gets "Not over Funnel" or "Not from Kiln's address".
- [ ] Phone switched off and saved: `tailscale serve status` no longer shows Kiln's entry, and another entry is unchanged.
- [ ] The phone camera reads the QR code in the light and the dark theme; pairing works; the page says "Paired as ...". Unpair on the PC, reload on the phone: "This phone is not paired."
- [ ] With the phone on mobile data and Tailscale off, the address does not load.

## 52.1 Start box

- [ ] Right-click **Claude**, pick another folder, press **Start**: the Session runs in that folder and in the account shown, in three clicks. Holding the button opens the same box, and letting go starts nothing.
- [ ] **Browse…** opens the system's folder dialog on Windows, macOS and Linux, and the chosen folder is selected in the box.
- [ ] With a second real account signed out, the box says so; **Sign in** opens the browser and the line goes once signed in.

## 54.2 Proposal cards and mock-ups

- [ ] `kiln decide ... --mock page.html`, then **Open mock-up**: the window opens and draws the page with a script and an image from its own folder, on Windows and Linux. On macOS the image draws and the script does not run.
- [ ] A mock-up with a link or `fetch` to a web address: nothing loads and the window stays on the page.
- [ ] macOS, a mock-up with no script holding `<link rel="preconnect">` and `<link rel="dns-prefetch">` to a listener and a host name you can watch: note whether a connection or a lookup arrives (it probably does).
- [ ] Windows and Linux, the same tags, with a DNS watch (and a listener) running: no lookup and no connection arrives.
- [ ] macOS, before scripts may run in mock-ups: in a build with `mock_scripts` returning true, a page whose script adds `<link rel="preconnect">` and `<link rel="dns-prefetch">` to a listener and a host name you can watch. Pass only if neither a connection nor a lookup arrives; otherwise scripts stay off.
- [ ] A long Skill proposal: the save buttons stay off until you scroll to the end, with the wheel and with the keyboard.
- [ ] Hold Enter and Space on a save button (on X11 too): one save at most.

## 58.1 Ghost director

Needs a real Claude and a throwaway repository named in `[[repos]]` with `checks`, and `[ghosts] on = true`.

- [ ] Label a one-line Ticket `agent-ready`, run `kiln ghost start`: it builds, runs the checks, reviews and rests before the pull request; `kiln ghost log` shows the stages.
- [ ] The builder calls `kiln stage implementing` without being refused by auto mode.
- [ ] A check that fails once is fixed in the same conversation.
- [ ] One real Ghost run uses a personal skill and a personal hook.
- [ ] On macOS or Linux, Ctrl+C during a step: note whether `claude` stays running.

## 58.2 Ghost pull requests

None of this has been tried against GitHub. Needs a throwaway repository with at least one Actions check, a real Claude and a stack of two sub-Tickets (the first `blocks` the second).

- [ ] With `merge = "when_green"` and the sentence in `CLAUDE.md` on `main`, both merge by themselves; the second is repointed to `main` and its checks run again first.
- [ ] Without the setting, and without the sentence, each stops at a pull request card.
- [ ] Right after a push, the card or merge does not come before the checks have appeared.
- [ ] A failing check reaches the Ghost with the job's name and log.
- [ ] The merged branch is deleted, also with "Automatically delete head branches" on.
- [ ] With `method = "squash"`, the second is rebased and merges.

## 55.2 Continue fresh

Needs a real Claude Session with a long conversation (or a low limit under Settings > Tokens).

- [ ] Press **Continue fresh**: the message stands unsent in the new Session's prompt, on several lines.
- [ ] Send it and ask for the next step: Claude names it without reading the old transcript.

## 59.1 Ghosts panel

Needs what 58.1 needs, in the app.

- [ ] With Ghosts on and a Ticket labelled `agent-ready`, the button and the panel show it working; no console window flashes during a check (Windows).
- [ ] Close the window while it works: Kiln stays, the computer stays awake; quitting asks, and ends the step.

## 64.1 The phone app

On an iPhone and on an Android phone, each paired with this Kiln:

- [ ] Add the page to the home screen and open it from there: Kiln's icon, no browser bars. If it asks for a code (iPhone keeps its own cookies), pair it there.
- [ ] Answer a card with one hand; type a note with the keyboard up (the box and its buttons stay above it), and once by dictation.
- [ ] Merge a test pull request: the second press is asked for in the same place.
- [ ] Turn on flight mode: the page greys and names the time; turn it off: it comes back by itself.
- [ ] Light and dark follow the phone; VoiceOver or TalkBack reads the tabs, a card and its buttons.

## 59.2 Settings and taking over

Needs what 58.2 needs, in the app: a test repository on GitHub with CI.

- [ ] In Settings, Ghosts, add the repository, pick merging, **Add it**, commit the line and bring it to the base branch: the page says the base branch has it.
- [ ] A real Ticket goes from the `agent-ready` label to a merged pull request.
- [ ] **Open** a working one: its step stops after the present tool call and the conversation resumes in a numbered pane in the worktree. Change a file, then **Give back** (and once by closing the Session): the Ghost commits it and goes on.

## 64.2 Staying awake

- [ ] With a paired phone and a card open, no agent working: after an hour away the screen may be off and the phone still reaches Kiln. `powercfg /requests` (or the macOS and Linux lists of 31.1) names the request.
- [ ] Answer the card: within a minute the request is gone.
- [ ] With "Keep the computer awake while something waits" off, or the phone unpaired, an open card does not hold the PC.

## 64.2 Notifications

On an iPhone (the app on the home screen) and on an Android phone, paired with this Kiln. Nothing has been sent to a real push service yet, so Apple's may refuse the signature's contact address (`mailto:kiln@example.com`).

- [ ] **Turn on notifications** asks for permission, and the button goes. It stays away after closing and opening the app.
- [ ] Phone locked, you away from the PC: a Ghost's question reaches it within 10 s. A press opens the app on that card, and the answer there lets the Ghost go on.
- [ ] A permission prompt, a question, a failed Ghost and a ready pull request each arrive once, naming only the kind and the Ticket ID.
- [ ] Answer one on the PC: its notification goes when the next one arrives or the app is opened.
- [ ] Nothing arrives while you type or move the mouse in Kiln, while Kiln is muted, or for a kind switched off in Settings.
- [ ] Push has never been tried on a real phone: turn notifications on, lock the phone, leave the PC and raise a card. A notification appears on the lock screen. If none does, note the phone and browser.
## Top bar

- [ ] Drag a top bar button along the bar: the others make room without flickering, **Esc** puts them back, and letting go outside the window or switching windows mid-drag saves nothing. With a Ghost working, the dot on **Ghosts** reads as moving.

## Cards, bars, panels, Ghosts and speed

Looks and real-service checks that no test can make.

- [ ] **A Ghost uses your own setup (R-G1).** Allow one real Ticket whose work calls for one of your personal skills, in a repository where one of your hooks fires. In the run's log the skill is used and the hook ran.
- [ ] **Parts of a tree's card (R-C7).** Run a Ghost tree of three parts, one of which fails. The card's **Parts** box lists failed and unfinished parts first, and one part unfolds at a time without the card jumping.
- [ ] **Start box (R-S2).** Right-click **Claude** in the Session bar with one account, then with several, then in a window under 660 px wide. One account: a narrow box with no account list. Several: folders left, accounts right, each scrolling by itself. Narrow: one column. Search and Start stay on the top line.
- [ ] **Only boxes with content (R-C8).** Look at a result card with only pictures and at one with an empty result. The first has one box; the second has the last message and one line of facts, with no empty box.
- [ ] **Wide view and pictures (R-C9).** On a result card with a before and after pair, press **Wider**, press a picture to grow it, press again. The card grows in place, then the picture fills the window with a divider to drag; **Esc** goes back one step each time. A single picture opens alone; note whether its first press changes anything you can see.
- [ ] **Decision card (R-C12).** Open a card with three options. The options read as a pick list, one is marked "default", the shortcuts stand on the buttons, and the chosen row alone shows what it gives up and gets. Note whether **Decline** wrapping to a second line is acceptable.
- [ ] **Ghosts button (R-G5).** With two Ghosts working the top bar button shows the moving mark and 2; when they end it shows neither. **Stop all** in the panel stops the working ones only.
- [ ] **Bar menus (R-B3).** Right-click, and press the menu key on, items of the top bar and of the status bar. Each shows Hide, its settings and the list of items.
- [ ] **Status bar size (R-B5).** Drag the bar's top edge from 11 to 18 px, and try 12 and 18 in a narrow window. The text and the 5h and 7d bars grow, and items drop from the bar rather than overlap.
- [ ] **Session bar marks (R-B7).** With entries numbered 1, 10 and 99 (or as high as you get), no status mark covers an icon or a number, and neither moves when a mark appears.
- [ ] **Wheel over the usage table's rows.** In a low window, with more than five rows in a group, scroll the wheel over the rows. Note whether the rows and the whole panel scroll at the same time; pass: only the rows move until they reach their end.
- [ ] **Graph tab drawing (60.2).** Open a parent Ticket with a blocker as a graph and compare it with what you expect: parent on top, a row per level, a dashed arrow from the blocker.
- [ ] **Stacked pull requests on a real repository (58.2).** In a test repository, allow two Tickets where B is blocked by A. A's branch is pushed and its pull request opened before B's, and B's is based on A's branch.

## Claude's prompt area (R-K1 to R-K7)

Needs a real Claude Code Session in a pane that is not yet full. Watch that the split does not jump while Claude redraws.

- [ ] **Sub-agent list.** Ask for work that starts several sub-agents. The list stays with the prompt box on the bottom edge and the empty rows stay above it.
- [ ] **Live streaming.** Ask for a long answer. The text grows from the top with the spinner line last, and the box stays on the bottom edge until the pane is full.
- [ ] **Live questions.** Make Claude ask a question and ask for a permission. Each sits on the bottom edge, and answering it by key and by mouse reaches the option under the pointer.
- [ ] **Pointing.** Select across the empty rows and copy, Ctrl+click (Cmd+click) a path below them and a character of the prompt. Each hits the row under the pointer, and the copy has no extra blank lines.

## Full output with folding (R-B1, R-B6, R-B7)

Ships switched off until tried (ADR-0034). Turn on **Settings > Claude > Full output with folding**, then start a new Claude Session.

- [ ] **Fold and open.** Have Claude run a command with long output. It shows a few rows and "… +N lines"; a click opens only that part, a second folds it. Answers, edits and permission prompts are whole.
- [ ] **Box.** Open a part taller than the pane. The wheel moves the box, then the conversation; dragging its lower edge resizes it.
- [ ] **While streaming.** Watch a long answer and a running command for flicker, with a real model, on each OS.

## Ghosts panel header (R-J1)

- [ ] **By eye.** Open the Ghosts panel at its usual width and at its narrowest. The two rows start at one left edge and nothing overlaps.
