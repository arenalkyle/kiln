# Phase 46: Text input and keys

## 46.1 Dictation, IME and line keys (builder)
- Files: `crates/app/src/terminal_view.rs`, `crates/core/src/terminal/keys.rs`, `MANUAL-CHECKS.md`, `docs/USER_GUIDE.md`.
- **Dictation and IME:** take over commit `1f7bf2a` of the local branch `local/dictation` (terminals had no input handler, so text without a key press was dropped). Review it as new code, above all that no key is typed twice. Then draw unfinished IME text at the cursor, underlined.
- **Line keys**, in Claude and in shells:

| | Start, end of line | Word by word |
| --- | --- | --- |
| macOS | Cmd+Left, Cmd+Right | Option+Left, Option+Right |
| Windows, Linux | Alt+Left, Alt+Right | Ctrl+Left, Ctrl+Right |

- They send what `Home` and `End` send now. A full-screen program that is not Claude keeps getting the plain key with its modifier. Alt+Shift+arrow still moves between panes.
- Check first: that Claude Code and the default shells (PowerShell, cmd, bash, zsh) take those bytes as start and end of line, also in a prompt of several lines. A shell that does not gets its own bytes in the table.
- Tests: the byte table for each system, program and modifier; an IME commit, a cancelled composition, a key that is also text (`ß`, dead keys, AltGr) typed once.
- By hand: Win+H and a Japanese IME in Claude and in PowerShell; fast typing without doubled letters.
- Done when: those pass and typing latency is unchanged in the smoke run.

Check first, done 2026-12-24 on Windows with the bytes sent through Kiln's terminal service: Claude Code 2.1.358 (a throwaway repository, nothing submitted), Windows PowerShell 5.1, `cmd` and bash 5.2 take Home and End as start and end of line, Claude and PowerShell also on the second line of a prompt. zsh and macOS could not be tried. zsh binds neither Home, End nor Ctrl+arrow by itself, so it gets its own bytes.

Decisions:
- zsh (told by the shell the terminal was started with) gets Ctrl+A and Ctrl+E for start and end, and Alt+B and Alt+F for words.
- macOS sends Alt+B and Alt+F for Option+arrow, to Claude and shells; Windows and Linux keep sending Ctrl+arrow.
- A full-screen program on macOS gets nothing for Cmd+arrow, as before: a terminal has no bytes for Cmd.
- With Shift added, an arrow is never a line key.
- A printable key without Ctrl or Alt is not sent from the key press: the platform's text input delivers it, once. So dead keys, AltGr and IMEs work, and a held key on macOS is still repeated by Kiln.

## 46.2 Ctrl+number (builder)
- Files: `crates/app/src/session_bar.rs` (`Numbers`), `crates/app/src/terminal_area/keymap.rs`, `crates/app/src/e2e/bar.rs`, `docs/adr/0010-sessions-are-numbered-terminals.md` (one line).
- Ctrl+1 to Ctrl+9 (macOS Cmd+1 to Cmd+9) goes to the Session that shows that number, in whichever pane, tab or window it is. Nothing happens when there is none.
- A new Session takes the lowest free number. A number is free once its terminal is gone. Restored Sessions keep theirs if free.
- Anything that outlives a terminal (cards, timeline, search) must not name an ended Session by number: check each place that prints one, and use the Ticket or the end of the Session's ID there.
- Check first: what Ctrl+digits send today and whether Claude Code or a shell uses them. `1` to `3` on a focused card stay as they are.
- Tests: reuse after closing; two windows; a number above 9; an ended Session's card after its number was reused.
- A "focus the Session bar" shortcut (`crates/app/src/terminal_area/keymap.rs`, with a test), so every bar action is reachable from a focused terminal.
- Done when: closing Session 2 of 3 and opening another gives 2, and Ctrl+2 goes there.

Check first, done 2026-12-24 from the key encoding (`crates/core/src/terminal/keys.rs`): in a terminal Ctrl+2 sends NUL, Ctrl+3 to Ctrl+7 send `ESC`, `0x1c` to `0x1f`, and Ctrl+1, 8 and 9 send nothing. PowerShell, bash, zsh and Claude Code are not known to bind Ctrl+digits (from their default keys, not tried live); the bytes keep their other keys (`Ctrl+[`, `Ctrl+\`, `Ctrl+Shift+6`). Cmd+digits send nothing.

Decisions:
- Ctrl+digits (macOS Cmd) are taken from the program, from a terminal area and from the Session bar. With the keyboard in a sidebar or a panel they do nothing.
- "Focus the Session bar" is `Ctrl+Shift+J` (macOS `Cmd+Shift+J`); it lands on the entry of the tab in front, and `Esc` on an entry goes back.
- A Session is its terminal (ADR-0010): it keeps its number while the terminal is open, also after its agent exited.
- A closed terminal that left a process running is named by its Ticket, else by the end of its Session's ID.
- `restore.json` keeps each terminal's number; a file without it gets the lowest free numbers in saved order.
