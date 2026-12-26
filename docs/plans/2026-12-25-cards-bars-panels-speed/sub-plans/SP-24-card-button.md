---
id: SP-24
title: "One card button: also rows 39, 49, 51"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-13, SP-19, SP-20]
base_sha:
status: done
---
## Goal

The status bar has one card button that shows what needs the user in the same box, and rows 39, 49 and 51 are fixed.

## Read first

Read only these sections. Spec: R-B4, decisions 015 and 033.

- `crates/app/src/ticker.rs:L347-455`
> pub fn segments(&self, cx: &gpui::App) -> Vec<Segment> {
- `crates/app/src/ticker.rs:L563-634`
> fn render_place(&self, place: Place, label: String, f: &Focused) -> AnyElement {
- `crates/app/src/ticker.rs:L918-946`
> fn render_cards_button(&self, cx: &mut Context<Self>) -> AnyElement {
- `crates/app/src/ticker.rs:L1028-1339`
> fn chip_id(kind: TickerKind) -> Option<&'static str> {
- `crates/app/src/ticker_model.rs:L30-62`
> /// What a click on an item does.
- `crates/app/src/ticker_model.rs:L218-286`
> pub fn build(input: &TickerInput<'_>) -> Vec<TickerItem> {
- `crates/app/src/cards_panel.rs:L335-378`
> pub fn is_open(&self, cx: &App) -> bool {
- `crates/app/src/cards_panel.rs:L471-476`
> fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
- `crates/app/src/live_card.rs:L40-81`
> pub(crate) fn fresh_suggestion(
- `crates/app/src/motion.rs:L305-314`
> pub fn wipe_in(id: impl Into<ElementId>, child: impl IntoElement) -> impl IntoElement {
- `docs/UI.md:L95-113`
> ## Status
- Pattern to follow for pure logic and its tests: `crates/app/src/ticker_model.rs`.

## Files

- Modify: `crates/app/src/ticker.rs`, `crates/app/src/ticker_model.rs`, `crates/app/src/status_bar_model.rs`, `crates/app/src/cards_panel.rs`, `crates/app/src/live_card.rs`
- Wiring: `crates/app/src/assets.rs` (register `icons/rotate-cw.svg`, the Lucide icon, the way `icons/inbox.svg` is)
- Test: the test modules of `ticker_model.rs`, `status_bar_model.rs`, `ticker.rs`; `crates/app/src/e2e/status_bar.rs`, `crates/app/src/e2e/live_card.rs`
- Docs: `docs/UI.md` (Status section)

## Interfaces

Consumes: `TerminalArea::account_names(&self) -> &[AccountName]` (SP-20); `ticker_model::build` and `TickerItem`, unchanged.

Produces:

```rust
// ticker_model.rs
pub struct CardButton { pub text: Option<String>, pub name: String, pub emphasis: bool, pub target: PanelTarget }
pub fn card_button(items: &[TickerItem]) -> CardButton;
// status_bar_model.rs: adds SegmentKey::NoFigures (priority 105, Group::Limits, item() None, Account tone)
pub fn with_account(segments: Vec<Segment>, hidden: &[String], account: Segment) -> Vec<Segment>;
// ticker.rs
fn fit_fresh(widths: &[(u8, f32)], compact: f32, available: f32) -> (bool, Vec<bool>);
// cards_panel.rs
pub fn close_from(&mut self, origin: &'static str, window: &mut Window, cx: &mut Context<Self>) -> bool;
```

## Tests

- `an_empty_card_button_is_the_icon_alone` (R-B4), in `ticker_model.rs`: no items, then text `None`, name `"Cards"`, emphasis `false`, target `Cards(CardFilter::All)`.
- `the_card_button_names_the_most_urgent_and_lists_the_rest` (R-B4), same file: the items for two waiting Sessions, one open decision and one info, then text `Some("Needs you · 2")`, name `"Cards: Needs you · 2, 1 decision, 1 info"`, emphasis `true`, target `NeedsYou`.
- `info_alone_opens_on_info` (R-B4), same file: one info card, then text `Some("1 info")`, emphasis `false`, target `Cards(CardFilter::Info)`.
- `an_account_without_figures_says_so` (row 39), in `status_bar_model.rs`: `with_account` of no segments and account "Work" gives keys `[Account, NoFigures]`, the second reading `"no figures yet"`; with a `FiveHour` segment it gives `[Account, FiveHour]`.
- `the_fresh_button_shrinks_before_anything_hides` (row 51), in `ticker.rs`: widths `[(110,100.0),(10,100.0),(100,120.0)]` (last is the suggestion), compact `60.0`; available 400 gives `(false, [true,true,true])`, 300 gives `(true, [true,true,true])`, 150 gives `(true, [true,false,false])`.
- `the_card_button_opens_and_closes_from_one_place` (R-B4), in `e2e/status_bar.rs`: with one open decision, press the painted `"cards"`, then `cards_open()` is `true` and the view is Decisions; switch the view inside, press again, then `cards_open()` is `false`.

## Steps

- [ ] Add `card_button`: text, emphasis and target come from `items[0]` (the order `build` gives is the urgency order); name is `"Cards: "` plus every item's text joined by `", "`. Keep `build`, `items()` and `perform()`, which `crates/app/src/smoke/ticker.rs` uses.
- [ ] Draw one bordered `Button` with id `CARDS`: the inbox icon and, when there is text, the text beside it in the same box, accent-filled when `emphasis`. Width: `HIT_TARGET` square alone, else it grows with the text. The name is both the tooltip and the accessible name (`.aria_label`, as the ghost rows of `crates/app/src/ghosts_panel.rs` do).
- [ ] A press calls `close_from(CARDS, ..)`; when that returns false, `show(target, Some(CARDS), cx)`. So a second press closes the panel even after the view was switched inside it.
- [ ] Make `CARDS` the one origin (`perform()` too); pulse the button whenever `Arrivals` returns anything. Delete the chip row and what only it used: `render_item`, `chip_id`, `Drag`, `DRAG_SLOP`, `CHIPS_KEEP`, `scroll`, `moved`, `over`. A `flex_1` spacer keeps the right side in place. In `fit`, always reserve the button's full width.
- [ ] Remove `Place::Session`, `STATUS_SESSION` and `has_session_button` with its two asserts in `e2e/live_card.rs`. The live view stays in the Session bar menu as "Session card". Move e2e checks that used the painted `"chips"` to `"cards"`.
- [ ] Row 39. Root cause: the account name is added only when some segment exists, and an account without data has an empty report, so the area is blank. Move that into `with_account`: with more than one account and no segment of group Limits, Spend or Tokens before hiding, add `NoFigures` after the name.
- [ ] Row 49: inside `fresh_suggestion`, wrap the content in `motion::wipe_in` with id `fresh-wipe-{place}-{session}`; the function still returns a `Div`.
- [ ] Row 51: give `fresh_suggestion` a `compact: bool`. Compact swaps the "Continue fresh" label for the `rotate-cw` icon (same tooltip, accessible name "Continue fresh") and keeps "Not now". Its width is `2 * HIT_TARGET + gap`. `fit_fresh` returns not compact only when the full width lets every entry show; the card's line passes `false`.
- [ ] Update `docs/UI.md`: one card button with its text, no scrolling chips, "no figures yet", the compact suggestion.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

The bar's size, drag and meter width (SP-25); right-click menus (SP-26); the panel's contents; removing Catch up (SP-19).

## Stop and report when
Standard.
