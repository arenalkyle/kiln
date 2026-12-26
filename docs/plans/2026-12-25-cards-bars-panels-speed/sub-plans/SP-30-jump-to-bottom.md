---
id: SP-30
title: Jump to the bottom of a terminal
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal
A scrolled-up terminal shows a round button that jumps to the bottom and marks new output.

## Read first
Read only these sections. Requirement R-T1, decision 022. Pattern to follow: `held_chip`, an overlay beside the terminal.
- `crates/app/src/terminal_view.rs:L329-371`
> fn sync_screen(&mut self) {

- `crates/app/src/terminal_view.rs:L808-815`
> fn go_live(&mut self) {

- `crates/app/src/terminal_view.rs:L1305-1350`
> fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {

- `crates/app/src/terminal_view.rs:L1530-1539`
> .children(self.handle.with_model(|m| m.held()).then(|| held_chip(cx)))

- `crates/app/src/terminal_view.rs:L1648-1671`
> fn held_chip(cx: &App) -> impl IntoElement {

- `crates/core/src/terminal/model.rs:L105-201`
> impl TermModel {

- `crates/app/src/motion.rs:L261-284`
> pub fn grow(

- `crates/app/src/e2e/scroll.rs:L17-70`
> fn hold_claude(h: &mut Harness) {

- `crates/app/src/e2e/scroll.rs:L425-460`
> fn pointer_over_a_pinned_view_finds_what_is_there() {

- `docs/UI.md:L101-103`
> Terminals keep a 12 px gutter at the right edge for a draggable scrollbar, shown whenever there is scrollback

## Files
Modify: `crates/app/src/terminal_view.rs`, `crates/core/src/terminal/model.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`
Test: `crates/app/src/e2e/scroll.rs`, `crates/core/src/terminal/model.rs`

## Interfaces
Consumes: `TermModel::display_offset()`, `scroll_to_bottom()`, `screen_epoch()`; `TerminalView::pinned()`.
Produces:
- `pub fn output_count(&self) -> u64` on `TermModel`: raised by one for each non-empty `feed_at`.
- `TerminalView` field `seen_output: Option<u64>`: the count when the view was first drawn scrolled up; `None` at the bottom.
- Test only: `pub fn jump(&self) -> Option<bool>` (`None` hidden, `Some(marked)` shown) and `pub fn jump_bounds(&self) -> Bounds<Pixels>`.

## Tests
- `output_is_counted` (R-T1), model.rs: a new model reads 0; `feed(b"a")` gives 1; `feed(b"")` stays 1; a resize stays 1.
- `scrolling_up_shows_the_jump_button_and_the_bottom_hides_it` (R-T1), scroll.rs: shell with history; at the bottom `jump()` is `None`; wheel up gives `Some(false)`; wheel back to offset 0 gives `None`.
- `new_output_marks_the_button_and_the_text_stays` (R-T1), scroll.rs: scrolled up, feed 5 lines; `jump()` is `Some(true)` and the first visible line is the same as before.
- `a_click_jumps_down_and_the_terminal_keeps_the_keyboard` (R-T1), scroll.rs: click the button; offset 0, the terminal is focused, `jump()` is `None`, a selection is still there.
- `the_button_sits_above_the_pinned_prompt` (R-T1), scroll.rs, held Claude: the button is 28 x 28, its bottom 8 px above the pinned prompt's top, its right edge 8 px left of the 12 px gutter.
- `a_full_screen_program_has_no_jump_button` (R-T1), scroll.rs: after `ESC[?1049h` and a wheel turn `jump()` is `None`.

## Steps
- [ ] Write the tests and see the view tests fail; add `output_count`.
- [ ] Shown exactly when `display_offset() > 0` (an alternate screen has no history, so it never shows there). New output is told apart from none by `output_count() > seen_output`, which also works when the scrollback is full; redraws in place (a spinner) count as output. Clear `seen_output` at offset 0 and on a screen swap in `sync_screen`.
- [ ] Draw it as a sibling of the terminal element: `HIT_TARGET` round, popover background and border, down-arrow icon, an 8 px dot in `theme.primary` at its top right when marked. Right offset `GUTTER` + 8 px. Bottom: 8 px above the pinned prompt when there is one (from the last frame's metrics), else 8 px from the bottom; 28 px higher while the "Selection kept" chip shows.
- [ ] Fade in and out with `transition` over `NORMAL` with `ease_out`, one id per terminal; gpui jumps to the end state under reduced motion. It takes no click once hidden.
- [ ] Role button, accessible name and tooltip "Jump to bottom", or "Jump to bottom, new output". The button occludes; on press it prevents default, so no selection starts. A click scrolls to the bottom, resets `router.pixel` and focuses this terminal; it does not clear the selection and sends nothing to the program. No new shortcut: typing already goes to the bottom.
- [ ] Never move the text: the button is an overlay and resizes nothing.
- [ ] Describe it after the scrollbar paragraph of `docs/UI.md` and in the USER_GUIDE's terminal part. Report changed screenshots.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
The scrollbar, the pinned prompt's behaviour, find.

## Stop and report when
Standard.
