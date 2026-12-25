# Findings 04a: docked panels and widths

## Docked panels

- Docked columns are built by `columns()` from the panel order: Sessions, Tickets, Diff, Todo and Ghosts. **Evidence:** `crates/app/src/app.rs:L474`
> fn columns(&self) -> Columns {

- Sessions default to the left side in `[panel_sides]`. **Evidence:** `crates/core/src/settings.rs:L115`
> sessions: Side::Left,

- Cards, Catch up and Retro are one `CardsPanel` driven by `PanelTarget`, not a docked column. **Evidence:** `crates/app/src/cards_panel.rs:L1200`
> ("Cards", PanelTarget::Cards(CardFilter::All), cards),

- Usage is a status-bar popover of 520 px. **Evidence:** `crates/app/src/usage_panel.rs:L30`
> pub const USAGE_WIDTH: f32 = 520.0;

- Todo and Ghosts are fixed 320 px wide. **Evidence:** `crates/app/src/todo_panel.rs:L73`
> pub const WIDTH: f32 = 320.0;

## Widths and drag

- The side panel limits are 200 px minimum and 640 px maximum. **Evidence:** `crates/core/src/ui_state.rs:L23-24`
> pub const SIDEBAR_MIN_WIDTH: f32 = 200.0;
> pub const SIDEBAR_MAX_WIDTH: f32 = 640.0;

- The terminals keep at least 480 px. **Evidence:** `crates/app/src/panel_sides.rs:L7`
> pub const TERMINAL_MIN: f32 = 480.0;

- The drag rubber band is 96 px. **Evidence:** `crates/app/src/app.rs:L52`
> pub(crate) const DIVIDER_STRETCH: f32 = 96.0;

- A drag is clamped to `widest` limited to 200 to 640 px; the overshoot is a visual band, not saved. **Evidence:** `crates/app/src/app.rs:L1088-1089`
> fn stretched(raw: f32, widest: f32) -> (f32, f32) {
>     let max = widest.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);

- `widest` is the window minus the terminal minimum, the other columns and the divider. **Evidence:** `crates/app/src/panel_sides.rs:L111`
> pub fn widest(&self, panel: Panel, window: f32) -> f32 {

- `arrange` drops the oldest open panel on the newest one's side while the panels do not fit. **Evidence:** `crates/app/src/panel_sides.rs:L138`
> while shown.len() > 1 && taken(&shown) > room {

- A panel closed for room is hidden like a closed one and returns when it fits. **Evidence:** `crates/app/src/app.rs:L544`
> fn sync_visible(&self, columns: &Columns, cx: &mut Context<Self>) {

- Panel widths are saved in `ui.json`, at format version 5. **Evidence:** `crates/core/src/ui_state.rs:L19`
> pub const UI_STATE_VERSION: u64 = 5;

## Unverified

Is there any 50% window share for panels? A search of `crates/app/src` for 0.5 and "half" found none for panels, so the effective cap is the 640 maximum and the 480 terminal floor.

Do Todo and Ghosts widths persist? Not verified in the code.
