# Findings: bars, top bar, status bar, usage panel

## 1. Left Session bar

- The bar is a fixed 68 px column. **Evidence:** `crates/app/src/session_bar.rs:L36`
> const WIDTH: f32 = 68.0;

- Each row is a 28 px hit target. **Evidence:** `crates/app/src/tokens.rs:L150`
> pub const HIT_TARGET: Pixels = px(28.0);

- The gap between parts is 4 px. **Evidence:** `crates/app/src/tokens.rs:L21`
> pub const XS: Pixels = px(4.0);

- The session number is not width-clamped (`flex_none`). **Evidence:** `crates/app/src/session_bar.rs:L1199-1212`
> .children(number.map(|n| {
>     div()
>         .flex_none()

- The status badge is offset `top(-6)` and `right(-8)` from the icon box. **Evidence:** `crates/app/src/session_bar.rs:L1110-1111`
> .top(px(-6.0))
> .right(px(-8.0))

- `badge()` returns the waiting badge first. **Evidence:** `crates/app/src/session_bar.rs:L271-273`
> fn badge(waiting: bool, warnings: usize, idle: bool, unsaved: bool) -> Option<Badge> {
>     if waiting {
>         Some(Badge::Waiting)

## 2. Top bar

- The top bar is a fixed `.child(...)` chain in `app.rs`; Search comes first. **Evidence:** `crates/app/src/app.rs:L1203`
> button("toggle-search", "icons/search.svg", "Search")

- The Tickets button shows only when `settings.tickets_enabled` is set. **Evidence:** `crates/app/src/app.rs:L1164`
> let tickets_button = self.settings.tickets_enabled.then(|| {

- The Ghosts button shows only while Ghosts are on, one runs, or its panel is open (C-006).

- The session bar opens its popover on right-click. **Evidence:** `crates/app/src/session_bar.rs:L1179-1184`
> MouseButton::Right,
> cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
> window.prevent_default();

- The session bar's tab drag (`DragTab`) can be reused for button reorder. **Evidence:** `crates/app/src/terminal_window.rs:L69`
> pub(crate) struct DragTab {

- The Todo list drag is a second drag to reuse. **Evidence:** `crates/app/src/todo_panel.rs:L745`
> .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))

- Panel order is a saved list, read by `opening_order`. **Evidence:** `crates/app/src/panel_sides.rs:L63-64`
> pub fn opening_order(saved: &[String]) -> Vec<Panel> {

## 3. Status bar

- The strip height is a constant, 32 px. **Evidence:** `crates/app/src/ticker.rs:L48`
> pub const STRIP_HEIGHT: f32 = 32.0;

- Status items follow the fixed order of `ITEMS`, which starts with the 5h and 7d limits. **Evidence:** `crates/app/src/status_bar_model.rs:L88-90`
> pub const ITEMS: [(&str, &str); 12] = [
>     ("five_hour", "5h limit"),
>     ("seven_day", "7d limit"),

- Hidden status items are stored in the Settings key `status_bar_hidden`. **Evidence:** `crates/core/src/settings.rs:L593`
> pub status_bar_hidden: Vec<String>,

- The 5h and 7d meters are 36 px wide and 6 px high. **Evidence:** `crates/app/src/ticker.rs:L59-60`
> const METER_WIDTH: f32 = 36.0;
> const METER_HEIGHT: f32 = 6.0;

- The inbox icon button is drawn by `render_cards_button`. **Evidence:** `crates/app/src/ticker.rs:L918`
> fn render_cards_button(&self, cx: &mut Context<Self>) -> AnyElement {

- The "Session" chip is `Place::Session`, shown for a focused terminal that has a session. **Evidence:** `crates/app/src/ticker.rs:L528`
> Place::Session => f.session.as_ref().map(|_| "Session".to_owned()),

- The card panel has a "Cards" tab, `PanelTarget::Cards(CardFilter::All)`. **Evidence:** `crates/app/src/cards_panel.rs:L1200`
> ("Cards", PanelTarget::Cards(CardFilter::All), cards),

- The card panel's catch-up tab is labelled "Since you last looked". **Evidence:** `crates/app/src/cards_panel.rs:L1202`
> ("Since you last looked", PanelTarget::CatchUp, true),

- The toolbar's Catch up button calls `toggle_catch_up`. **Evidence:** `crates/app/src/app.rs:L1224`
> t.update(cx, |t, cx| t.toggle_catch_up(window, cx));

## 4. Usage panel

- Usage columns are `COLUMNS`. **Evidence:** `crates/app/src/usage_panel.rs:L33`
> pub const COLUMNS: [&str; 5] = ["in", "out", "cache read", "efficiency", "cost (about)"];

- The changes table has its own `CHANGE_COLUMNS`. **Evidence:** `crates/app/src/usage_panel.rs:L38`
> const CHANGE_COLUMNS: [&str; 5] = ["stored", "out", "re-read", "", "cost (about)"];

- Per-Session rows are labelled `Session {n}`, with the number from the bar. **Evidence:** `crates/app/src/usage_panel.rs:L173`
> Some(n) => format!("Session {n}"),

- Cells are right-aligned and fixed width (`CELL`). **Evidence:** `crates/app/src/usage_panel.rs:L406`
> .map(|c| div().flex_none().w(px(CELL)).text_right().child(c)),

## 5. Settings storage

- Settings are the `Settings` struct in `crates/core/src/settings.rs`. **Evidence:** `crates/core/src/settings.rs:L529`
> pub struct Settings {

- Settings are stored at `<config_dir>/settings.toml`, in the OS config dir. **Evidence:** `docs/FORMATS.md:L5`
> Location: OS config dir, `<config_dir>/settings.toml`

## Unverified

Does the status badge reach the first digit of the session number? The badge hangs 8 px into the 4 px gap, which is the likely cause of the clock collision; no run has shown it.

What are the pixel sizes of the gpui-component icons (`.small()`, `.xsmall()`)? Not read.

Are Search, Catch up, Diff, Todo, Mute and Settings always shown? Not checked against the render branches.

Is there any setting for top-bar order or visibility? A search of `crates/core/src` for "toolbar" found nothing; this is not yet a settled fact.

Do usage table columns have separators or borders? Not seen in a run.

Are unknown keys in `settings.toml` preserved on save? Not checked.
