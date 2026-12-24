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

## 47.2 Ctrl+click moves the cursor (builder)
- Files: `crates/app/src/terminal_view.rs`, `crates/core/src/terminal/prompt_box.rs`, `docs/USER_GUIDE.md`.
- Ctrl+click (macOS Cmd+click) in Claude's prompt text moves the text cursor there. On a link or path it opens it, as today.
- It sends arrow keys: up or down for wrapped and real lines, then left or right, counted in characters as Claude counts them (a wide character is one step). At most 2,000 keys, in one write.
- Check first, with a real Claude Code: wrapped lines, wide characters, emoji, a pasted-text placeholder, vim mode. Where it lands wrong, that case does nothing.
- If plain text of one and several lines is not exact, do not ship it; write down why and tell the user.
- Tests: the key count for each fixture; clicks outside the text do nothing.
