---
id: SP-25
title: Status bar size and wider limit bars
kind: code
repo: kiln
model: sonnet
depends_on: [SP-23, SP-24]
base_sha:
status: todo
---
## Goal

The status bar's text size (11 to 18, default 12) is set by dragging its top edge or in Settings, everything in the bar scales with it, and the 5h and 7d bars are 72 px wide at the default.

## Read first

Read only these sections. Spec: R-B5, R-B6, decisions 015 and 033.

- `crates/app/src/ticker.rs:L47-71`
> /// Height of the strip: a row of chips as tall as the hit target, and its border.
- `crates/app/src/ticker.rs:L553-558`
> fn text_width(text: &str) -> f32 {
- `crates/app/src/ticker.rs:L637-760`
> pub(crate) fn meter_bar(p: u32, theme: &gpui_component::Theme) -> impl IntoElement {
- `crates/app/src/ticker.rs:L1143-1339` (after SP-24 the lines have moved; find the same names)
> let widths: Vec<(u8, f32)> = places
- `crates/app/src/settings_view/sections/terminal.rs:L14-21`
> impl SettingsView {
- `crates/app/src/settings_view/sections/terminal.rs:L94-112`: the stepper to follow
> fn draw_font_size(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
- `crates/app/src/settings_view/sections/status_bar.rs:L35-69`
> pub(in crate::settings_view) const SECTION: Section = Section {
- `crates/app/src/terminal_area.rs:L883-889`
> /// The status bar items switched off.
- `crates/app/src/app.rs:L320`, where `AppView` takes the area's events
> self.area_sub = Some(cx.subscribe(&area, |this, _, ev: &AreaEvent, cx| {

## Files

- Modify: `crates/app/src/ticker.rs`, `crates/app/src/settings_view/sections/status_bar.rs`, `crates/app/src/settings_view.rs`, `crates/app/src/terminal_area.rs`, `crates/app/src/app.rs`
- Wiring: `crates/app/src/live_card.rs` (new `meter_bar` arguments)
- Test: the test modules of `ticker.rs`, `crates/app/src/e2e/status_bar.rs`, `crates/app/src/e2e/settings_new.rs`
- Docs: `docs/UI.md` (Status section)

## Interfaces

Consumes: `pub status_bar_text: u32; // 12, clamped 11..=18 on load` (SP-18); `AppView::change_settings(&mut self, f: impl FnOnce(&mut Settings), window, cx)` (SP-23).

Produces:

```rust
// app/src/ticker.rs
pub fn strip_height(text: u32) -> f32;                       // 32 * text / 12
pub fn meter_width(text: u32) -> f32;                        // 72 * text / 12
fn text_for_height(height: f32) -> u32;                      // (height * 12 / 32).round(), clamped 11..=18
pub(crate) fn meter_bar(p: u32, width: f32, height: f32, theme: &gpui_component::Theme) -> impl IntoElement;
// terminal_area.rs
pub fn status_bar_text(&self) -> u32;                        // 12 without a Workspace
// terminal_area.rs: new variant AreaEvent::StatusBarText(u32)
```

## Tests

- `the_strip_and_meters_grow_with_the_text` (R-B5), in `ticker.rs`: `strip_height` of 11, 12, 15, 18 is `29.333` (within 0.001), `32.0`, `40.0`, `48.0`.
- `the_limit_bars_are_72_px_at_the_default_size` (R-B6), same file: `meter_width` of 11, 12, 15, 18 is `66.0`, `72.0`, `90.0`, `108.0`.
- `a_drag_snaps_to_whole_text_sizes_and_stops_at_the_limits` (R-B5), same file: `text_for_height` of `strip_height(10)`, `strip_height(40)`, `38.0`, `39.0` is `11`, `18`, `14`, `15`.
- `a_bigger_bar_drops_items_in_the_same_order` (R-B5), same file: for one list of segments at a fixed width, the keys `fit` shows at text 18 are a subset of those at 11, and `FiveHour` is in both.
- `dragging_the_top_edge_saves_the_size_once` (R-B5), in `e2e/status_bar.rs`: press the painted `"status-resize"`, move up 8 px in two steps, check the file still says 12, release; the saved `status_bar_text` is `15` and the painted `"strip"` is 40 px high.
- `a_double_click_on_the_edge_resets_the_size` (R-B5), same file: from a saved 18, a double-click gives a saved `12`.
- `the_status_bar_text_size_steps_and_saves` (R-B5), in `e2e/settings_new.rs`: from 12, press "+" twice and save; the saved value is `14`; at 18 "+" is disabled.

## Steps

- [ ] Add `strip_height`, `meter_width` and `text_for_height`. Scale by `text / 12`: strip height, `METER_HEIGHT`, meter width (base 72, was 36), `BOX_HEIGHT`, `ICON_WIDTH`, `PLACE_MAX`, and `CHAR_WIDTH` in `text_width`, so `fit`, `segment_width` and the fresh widths follow.
- [ ] Every text in the strip, button labels and the card button's included, is `text` px; icons are `16 * text / 12`; button heights are `HIT_TARGET * max(1, text / 12)`. `live_card.rs` keeps 36 by 6.
- [ ] `measure_strip` also redraws on a height change. Panels above the bar use `bottom_full` and need no change.
- [ ] Add a 4 px handle along the strip's top edge (`CursorStyle::ResizeUpDown`, debug name `status-resize`, tooltip "Drag to resize, double-click to reset"). While dragging, the height is the start height plus how far the pointer moved up, and the bar previews `text_for_height` of it. Release saves once, and only if the value changed; a release outside the bar or the window also ends the drag.
- [ ] Saving: emit `AreaEvent::StatusBarText(n)`. `AppView` calls `change_settings(|s| s.status_bar_text = n, ..)`; make its area subscription `subscribe_in` so that it has a window. A double-click sends 12.
- [ ] On the Status bar settings page add "Status bar text size" (key `status_bar_text`, default "12 px", reset button) with the stepper from the Terminal section; it replaces the row SP-18 made for this key. Its description says the top edge of the bar can be dragged too.
- [ ] Update `docs/UI.md`: the size range, the drag, the double-click, 72 px limit bars.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

The card button's behaviour (SP-24); right-click menus (SP-26); the top bar and `change_settings` itself (SP-23); the meter on the Session card.

## Stop and report when
Standard.
