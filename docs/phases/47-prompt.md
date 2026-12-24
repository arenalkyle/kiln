# Phase 47: Claude's prompt

Both change `terminal_view.rs`, so one after the other.

## 47.1 The prompt stays while you scroll up (builder)
- Files: new `crates/core/src/terminal/prompt_box.rs`, `crates/app/src/terminal_view.rs`, `e2e/scroll.rs`, `docs/UI.md`, `MANUAL-CHECKS.md`.
- Asked: scroll up to read, keep typing, and see the text as if the prompt were in view.
- **Prototype first**, thrown away after: from recorded Claude Code screens, find the rows of the prompt box and what is under it. Work from the cursor's row outwards to the box's rules. Record at least: empty, several lines, a menu open, a permission prompt, `/` commands, a narrow pane, the full-screen renderer.
- `prompt_box(&TermModel) -> Option<Range<Line>>`, pure. `None` when unsure.
- When a Claude Session is scrolled up and the box is found, those live rows are drawn over the bottom of the pane, above a thin rule, and the scrolled text ends above them. It is a second view of the same rows; nothing is sent to Claude and no terminal is resized. At most half the pane.
- Typing, pasting and moving the cursor no longer jump to the bottom there. Enter that submits, and Esc on an empty prompt, do. A permission prompt or question always brings the bottom into view.
- `None`, a shell, or another program: as today.
- Clicks on the pinned rows act on the live rows. Selection does not cross the rule.
- Fallback if the prototype cannot find the box in 9 of 10 recordings: pin the last rows from the cursor's row down, and tell the user.
- Tests: the recordings as fixtures; a resize while pinned; output streaming while scrolled up does not move the text being read.
- Done when: with a real Claude streaming, the read position holds to the pixel while a prompt is typed and sent.

Decisions:

- Prototype (Claude Code 2.1.358): the text cursor is shown and stands in the box, between two rules as wide as the screen, the first row starting with `❯` or `!`; dialogs hide the cursor. Found on 14 of 14 recorded prompts, so the fallback is not used.
- A choice is waiting when the cursor is hidden and the screen ends in "esc to cancel"; read from the screen, so the view needs no Session state.
- No recording covers the plan-approval dialog, so it is not known to end in "esc to cancel"; if it does not, the view stays where it is while that dialog waits. It is a manual check.
- Where the box is above the screen bottom and the view is scrolled only a little, the scrolled text ends where it would show the box a second time; the rows from there to the line are blank.
- Those blank rows count as empty: nothing to open or hover there, and a double or triple click only clears the selection. A program reading the mouse still gets the click.
- Find scrolls to a match hidden behind the pinned rows, to the middle of what they leave, and tints matches in them.
- A box taller than half the pane shows its end, or from the cursor's row where that is higher.
- `Enter` after a backslash adds a line and holds the view; so does every key but `Enter` and `Esc` without modifiers.
- Besides the listed files: `terminal/snapshot.rs` (rows of the live screen), `terminal/select.rs` and `terminal/linktext.rs` (a row below a scrolled viewport is a live one).

Left over:

- `terminal_view.rs` (~455) `check_hover` should also require the pointer index inside the hovered range.
- `find.rs` (~329): in panes under 7 rows a right-half match sits under the Find bar.

## 47.2 Ctrl+click moves the cursor (builder)
- Files: `crates/app/src/terminal_view.rs`, `crates/core/src/terminal/prompt_box.rs`, `docs/USER_GUIDE.md`.
- Ctrl+click (macOS Cmd+click) in Claude's prompt text moves the text cursor there. On a link or path it opens it, as today.
- It sends arrow keys: up or down for wrapped and real lines, then left or right, counted in characters as Claude counts them (a wide character is one step). At most 2,000 keys, in one write.
- Check first, with a real Claude Code: wrapped lines, wide characters, emoji, a pasted-text placeholder, vim mode. Where it lands wrong, that case does nothing.
- If plain text of one and several lines is not exact, do not ship it; write down why and tell the user.
- Tests: the key count for each fixture; clicks outside the text do nothing.

Decisions:

- Check first (Claude Code 2.1.358, classic renderer, 40 columns, no message sent): arrows in one write land exactly on one and several lines, wrapped and word-cut rows, wide characters, `@` files typed without a menu, and in vim insert and normal mode.
- The keys are left to the start of the cursor's row, up or down, then right: every left and right stays in one row, so a word wrap, a cut word and a real line end need no telling apart, and no remembered column matters.
- A row with a `[Pasted text #]`, `[Image #]` or truncation placeholder, on either end of the move, does nothing: Claude passes it as one step.
- A row with a zero-width character, a flag or a skin tone, on either end, does nothing: cells and Claude's characters can differ there.
- An `@` word before the cursor keeps it on its row: an open file menu takes the up and down arrows.
- A click past the end of a row's text, or on dim suggestion text, does nothing.
- A program reading the mouse (the full-screen renderer) gets the click instead.
- The cursor must be shown, as in 47.1. With a fresh config Claude Code 2.1.358 hid it and drew its own; `CLAUDE_CODE_ACCESSIBILITY=1` showed it. Then neither 47.1 nor 47.2 does anything.
