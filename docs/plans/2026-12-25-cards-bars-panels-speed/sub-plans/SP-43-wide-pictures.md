---
id: SP-43
title: Wide view and pictures
kind: code
repo: kiln
model: sonnet
depends_on: [SP-42]
base_sha:
status: done
---
## Goal

A result card grows in place to a wide view, its pictures grow and then open at window size with before and after compared, and Escape goes back a step at a time.

## Read first

Read only these sections.
- SPEC.md R-C9 and R-C10; decisions 007, 008, 029.
- `crates/app/src/cards_panel.rs:L103` (read to line 132)
> /// Width of the panel; the status bar keeps it inside the window.
- `crates/app/src/cards_panel.rs:L681` (read to line 685)
>             CardCmd::Escape(id) => {
- `crates/app/src/cards_panel.rs:L1606` (read to line 1671)
> /// A list that scrolls (and bounces) once it is taller than the panel allows.
- `crates/app/src/terminal_window.rs:L560` (read to line 601)
>             open,
- `crates/app/src/ticker.rs:L264` (read to line 278)
>     /// Where the panel grown from chip `id` starts, from the strip's left edge.
- `crates/app/src/image_view.rs:L414` (read to line 448)
> ///
- `crates/app/src/image_view.rs:L597` (read to line 648)
> fn cached(path: &Path, cx: &mut App) -> Option<Picture> {
- `crates/app/src/page_shots_view.rs:L45` (read to line 70), the pattern for reading pairs (it shows them side by side, with no divider)
> /// The pages of a Session's card. Reads files: call it off the UI thread.
- `crates/core/src/result.rs:L342` (read to line 373)
> /// Raises the result card of every Session of this Workspace that ended within
- `crates/app/src/motion.rs:L73` (read to line 85)
> pub fn settle(id: impl Into<ElementId>, target: f32, window: &mut Window, cx: &mut App) -> f32 {
- `docs/UI.md:L11` (read to line 24)
> ## Motion

## Files

- Create: `crates/app/src/wide_view.rs` (pure), `crates/app/src/cards_panel/viewer.rs`.
- Modify: `crates/app/src/cards_panel.rs`, `crates/app/src/cards_panel/result.rs`, `crates/core/src/result_record.rs`, `crates/core/src/result.rs`, `crates/app/src/terminal_window.rs`, `crates/app/src/ticker.rs` (`anchor` takes the width), `crates/app/src/image_view.rs` (`cached` becomes `pub(crate)`), `crates/app/src/main.rs`, `docs/UI.md`.
- Test: `wide_view.rs`, `result_record.rs`, `crates/app/src/e2e/cards.rs`.

## Interfaces

Consumes: SP-42's `ResultView`, `BoxKind`, `picture_path`; `image_view::surface`.

Produces:
```rust
// app wide_view.rs
pub struct Shot { pub card: String, pub index: usize }
pub struct Look { pub wide: Option<String>, pub grown: Option<Shot>, pub open: Option<Shot>, pub split: f32 }
impl Look {
    pub fn widen(&mut self, card: &str);      // wide == card -> None, else Some(card)
    pub fn press(&mut self, shot: Shot);      // grown == shot -> open = shot, split = 0.5; else grown = shot
    pub fn back(&mut self) -> bool;           // clears the first of open, grown, wide; false when none
    pub fn nudge(&mut self, by: f32);         // split + by, within 0..=1
    pub fn drag_to(&mut self, at: f32);       // at, within 0..=1
}
pub fn panel_width(window: f32) -> f32;       // min(960, window - 16)
pub fn columns<T: Clone>(boxes: &[T], leading: &[bool]) -> (Vec<T>, Vec<T>);
pub fn picture_name(path: &Path) -> String;   // the file name
// app CardsPanel
pub fn width(&self, window: f32) -> f32;      // 460, or panel_width when look.wide is some
pub fn render_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement>;
// core result_record.rs
```

Rules:
- `columns`: one or two boxes all go left. Otherwise left takes those marked leading (Pictures, Changed); with none marked, the first half rounded up. Two columns, `space::MD` apart, only when wide and right is not empty.
- Wide: a header button (maximise icon, "Wider" / "Narrower") and `w` on the focused card. The panel lists only that card; its list may be `max(440, window height - 160)` high. Width animates with `motion::settle`, and the anchor uses the same width, so it stays inside the window.
- A picture is a tab stop; Enter is a press. Grown: full box width, a pair one above the other.
- Escape, on the card and on the panel (`ClosePanel`), calls `back()` first; then today's collapse and close. Closing the panel resets `Look`.
- Viewer: covers the window, opaque, added by `terminal_window.rs` as a deferred last child (not nested inside the panel's). Caption on top, 28 px "Close". A pair: both `surface`s fit the same box, "Before" clipped at `split` over "After", with a divider and 28 px handle; drag moves it, Left and Right move 0.05, Home and End go to 0 and 1. A single picture has no divider. Key context `KilnViewer`. It takes the keyboard and gives it back to the card.
- Missing or unreadable file, in the card and the viewer: `picture_name`, never an empty box.
- Page pairs are already in the record: SP-39 copies them when the agent gave no pictures. The view only draws what the record holds.
- Reduced motion: GPUI jumps to the end state; add no animation of your own.

## Tests

- `a_second_press_opens_the_picture` (R-C9), `wide_view.rs`: press s → grown s, open none; press s → open s, split 0.5.
- `escape_goes_back_one_step_at_a_time` (R-C9): widen, press twice → `back()` is true three times, clearing open, grown, wide; the fourth is false.
- `the_divider_stays_inside_the_picture` (R-C9): from 0.5, `nudge(0.05)` → 0.55 (within 1e-6); `drag_to(1.4)` → 1.0; `nudge(-2.0)` → 0.0.
- `the_wide_view_fits_the_window` (R-C9): 1400 → 960.0; 900 → 884.0.
- `two_columns_need_three_boxes` (R-C9): `[a, b]` → `([a, b], [])`; `[n, o, p]` unmarked → `([n, o], [p])`.
- `a_picture_that_is_gone_keeps_its_name` (R-C10): `picture_name("x/gone.png")` → "gone.png".
- `w_widens_and_escape_narrows` (R-C9), e2e: `w` → `look.wide` is the card; Escape → `None`, panel open; Escape → panel closed.

## Steps
- [ ] Write `wide_view.rs` with its tests; they pass.
- [ ] Wide view: header button, `w`, two columns, width and anchor; the e2e test passes.
- [ ] Picture presses, `viewer.rs` with its key bindings, mouse and keys.
- [ ] Write the wide view, viewer keys and Escape order into docs/UI.md.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Box rules and look (SP-42), Save as page (SP-44), decision cards' use of the wide view (SP-45), the phone (SP-46), the Session card's own pictures.

## Stop and report when
Standard.
