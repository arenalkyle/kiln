---
id: SP-23
title: "Top bar module: order, hiding, Ghosts mark"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-19, SP-20]
base_sha:
status: todo
---
## Goal
The top bar is its own module: its buttons can be dragged into an order, hidden in Settings, and the Ghosts button marks work in progress.

## Read first
Read only these parts. SPEC R-B1, R-B2, R-G4, R-G5; decisions 012, 017, 033; `docs/UI.md` headings "Motion", "Interaction laws", "Title bar", "Ghosts panel".
- `crates/app/src/app.rs:L947` (`settings_saved`), L1012-1083 (mute and background saves), L1112-1336 (`render`).
>     fn settings_saved(&mut self, saved: Settings, window: &mut Window, cx: &mut Context<Self>) {
- `crates/app/src/toolbar.rs` (170 lines).
- `crates/app/src/settings_view/sections/status_bar.rs`: the pattern for the Settings control.
- `crates/app/src/terminal_window.rs:L68` (`DragTab`): how a dragged item looks.
> #[derive(Clone)]
- `crates/app/src/motion.rs:L31`: `pulse`.
> /// Strength of a single pulse at `t`: 0 at both ends, 1 a quarter of the way in.

## Files
- Create: `crates/app/src/top_bar.rs`, `crates/app/src/e2e/top_bar.rs`
- Modify: `crates/app/src/app.rs`, `crates/app/src/motion.rs`, `crates/app/src/settings_view.rs`, `crates/app/src/settings_view/sections/layout.rs`
- Wiring: `mod top_bar;` in `main.rs` and in `e2e.rs`
- Test: `crates/app/src/top_bar.rs`, `crates/app/src/e2e/top_bar.rs`
- Docs: `docs/UI.md` ("Title bar", "Ghosts panel", "Settings"), `docs/USER_GUIDE.md` (the top bar list)

## Interfaces
Consumes: `Settings::top_bar` (SP-18), `Settings::tickets_enabled`. Produces, copied from PLAN.md:

```rust
pub enum TopItem { Search, Diff, Tickets, Todo, Ghosts, Mute, Settings }
pub const TOP_ITEMS: [(TopItem, &str, &str); 7];             // item, saved name, label
pub fn ordered(saved: &[String]) -> Vec<TopItem>;            // unknown names ignored, new ones at their default place
pub fn moved(order: &[TopItem], item: TopItem, to: usize) -> Vec<TopItem>;
// app.rs: AppView::change_settings(&mut self, f: impl FnOnce(&mut Settings), window, cx)
```

Decided here:

```rust
pub fn shown(order: &[TopItem], hidden: &[String], tickets: bool) -> Vec<TopItem>;
pub fn drag_started(dx: f32) -> bool;                        // dx.abs() > 4.0
pub enum Mark { Moving, Still }
pub fn ghosts_mark(running: usize, reduce_motion: bool) -> Option<Mark>;
pub fn name_of(item: TopItem) -> &'static str;
// AppView
pub(crate) fn top_shown(&self) -> Vec<TopItem>;
```

- `TopItem` derives `Clone, Copy, Debug, PartialEq, Eq, Hash`. Saved names are `search, diff, tickets, todo, ghosts, mute, settings`; labels are the variant names.
- `ordered` keeps the known saved names once each, in saved order, then inserts each missing item, in default order, after the nearest earlier default item already there, else at the front.
- `moved` takes the item out and puts it at `to`, capped at the end.
- `shown` drops hidden names (never Settings) and Tickets while Tickets are off.
- `change_settings` loads the file with `Settings::load_from`, applies `f`, saves, calls `savings::observe` and then `settings_saved`, so another process's change is not lost. A load or save error becomes a notice and nothing changes.
- A thin rule stands before the trailing run of Mute and Settings, if either is still at the end.
- Mute and Settings stay icon only; the others go compact below 820 px as now.
- The drag is this module's own, because GPUI starts its drag at 2 px. Press remembers the button and x; past 4 px the drag starts; over another button the others make room at once (`moved`); release saves the names with `change_settings` and does not click the button. Escape (an `intercept_keystrokes` subscription held for the drag) restores the old order. A move with no left button held ends the drag without saving.
- The Ghosts button shows unless hidden, whether Ghosts are on or off. With one or more working it has the count and a 6 px dot on its icon, pulsing in opacity; with reduced motion the dot is still. With none, neither. The tooltip stays `working_tip(running)`.
- Keyboard way to move: the `top_bar` row in Settings becomes a control in the Layout section: one line per item in the current order with a check box (Settings: checked and disabled) and "Move left" / "Move right" buttons (ids `top-left-<name>`, `top-right-<name>`; disabled at the ends). Reset restores the defaults.

## Tests
In `top_bar.rs`:
- `an_unknown_name_is_ignored_and_a_new_button_takes_its_default_place` (R-B1): `["ghosts","search","diff","bogus","todo","mute","settings"]` gives `[Ghosts, Search, Diff, Tickets, Todo, Mute, Settings]`; `[]` gives the default order.
- `a_moved_button_lands_at_its_new_place` (R-B1): default order, Ghosts to 0 gives `[Ghosts, Search, Diff, Tickets, Todo, Mute, Settings]`; Search to 99 gives `[Diff, Tickets, Todo, Ghosts, Mute, Settings, Search]`.
- `settings_is_never_hidden_and_tickets_show_only_while_on` (R-B2): default order, hidden `["todo","settings"]`, tickets false gives `[Search, Diff, Ghosts, Mute, Settings]`.
- `a_drag_starts_only_past_4_px` (R-B1): 4.0 false, 4.5 true, -4.5 true.
- `the_mark_moves_only_while_ghosts_work` (R-G5): `(0,false)` None, `(1,false)` Moving, `(2,true)` Still.

In `e2e/top_bar.rs`:
- `a_saved_order_and_a_hidden_button_are_read_back` (R-B1): `change_settings` to order `ghosts, search, diff, tickets, todo, mute, settings`, hidden `["diff","tickets"]`: `top_shown()` and the file both say `[Ghosts, Search, Todo, Mute, Settings]`.
- `the_ghosts_button_shows_while_ghosts_are_off` (R-G4): new Workspace: `top_shown()` holds Ghosts; after hiding `ghosts`, it does not.
- `a_change_keeps_what_another_process_wrote` (R-B2): write `id_prefix = "ZZ"` into the file, then hide `diff` through `change_settings`: the file has both.

## Steps
- [ ] Write the pure tests and functions; they pass.
- [ ] Move the buttons out of `AppView::render` into `top_bar.rs`, drawn from `shown(ordered(..))`; the existing e2e tests pass.
- [ ] Add `change_settings` and the e2e tests; they pass.
- [ ] Add the drag.
- [ ] Add the mark in `motion.rs` and on the Ghosts button.
- [ ] Add the Settings control in place of the hidden row.
- [ ] Update the docs.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- Right-click and menu key lists on either bar (SP-26).
- The status bar (SP-24, SP-25) and panel widths (SP-28).
- The Ghosts panel's own switch and model selectors (SP-36).

## Stop and report when
Standard.
