# Claude prints in full and the view folds it

Status: accepted (2026-12-30)

## Context

In its normal mode Claude Code shortens commands, output and messages, and ignores the mouse. Its Ctrl+O opens the whole conversation. The owner wants a click to open one line in place. Today each drawn row is one terminal line.

## Decision

- When the folding switch is on, Sessions in normal mode get `"verbose": true` in the settings file Kiln passes with `--settings`. The user's own Claude settings are not written.
- The terminal keeps everything Claude printed. Which parts are open, and the size of a box, is kept in memory with the terminal, shared by its views, is not saved, and never changes the terminal's text.
- One row map in `core` turns drawn rows into terminal lines and back. Drawing, clicks, selection, Find, links, scrolling and the fixed prompt area all use it.
- A part whose start or end is not clear is drawn in full.
- Folding ships switched off until the owner has tried it.

## Considered options

- **Ctrl+O sent by a click**: rejected by the owner; it opens everything.
- **A hidden Claude that renders the clicked entry**: rejected by the owner; it needs a match between screen and conversation file, which can be wrong.
- **Fullscreen mode**: rejected; it loses Kiln's scrollback, Find and selection.

## Consequences

- Kiln depends on how Claude Code marks its blocks on screen; a new version can break folding, which then shows text in full.
- Scrollback fills faster, since full output counts toward its limit.
- About 19 functions change from terminal lines to the row map.

## Trial (2026-12-30): passed

Real Claude Code 2.1.358 against a stand-in model, in a Kiln terminal on Windows (`crates/app/src/e2e/fold.rs`, run by hand). No answer, edit or dialog row was hidden while streaming, at a permission prompt, at a question, with the sub-agent list, or during a command taller than the pane, and a click opened only its own part.

Seen, for the work that follows:

- A running command taller than the pane left a second, partial copy in the scrollback.
- A running header blinks. A finished command's header that stayed in scrollback without "●" never folds; it shows in full. Thinking above it must not take the header and its output as its own.

Not tried: how it looks to the eye (flicker), a real model, macOS and Linux.
