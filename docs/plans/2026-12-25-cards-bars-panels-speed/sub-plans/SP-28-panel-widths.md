---
id: SP-28
title: Panel widths in the window
kind: code
repo: kiln
model: sonnet
depends_on: [SP-04, SP-23, SP-25, SP-27]
base_sha:
status: done
---
## Goal
In the window, Tickets, Diff, Todo and Ghosts share at most half of it, are each resizable, and keep their widths.

## Read first
Read only these sections; line numbers are from before SP-04 and SP-23, so grep the names.
- SPEC.md R-P1, R-P2, R-P4 (grep them); decisions 013, 032; "Rules" and "Interfaces" of `SP-27-width-model.md`.
- `crates/app/src/panel_sides.rs` (L111-179) (`widest`, `arrange`, `dragged_width`) and `crates/app/src/panel_sides.rs` (L236-318) (their tests).
- `crates/app/src/app.rs`: `columns`, `column`, `diff_width`, `drag_sidebar`, `end_sidebar_drag`, `stretched`, `bump`, `set_sidebar_collapsed`, `set_diff_panel_collapsed`, `set_todo_open`, `set_ghosts_open`, `save_muted`, and the `is_unfolded` observer.
- `crates/app/src/e2e/panels.rs` (L16-151).
- docs/UI.md: grep "Rubber band", "HIT_TARGET" and "Ghosts panel".
- Pattern: the existing Tickets and Diff dividers in `column`.

## Files
- Modify: `crates/app/src/app.rs`, `crates/app/src/panel_sides.rs`, `crates/app/src/todo_panel.rs`, `crates/app/src/ghosts_panel.rs`, `crates/app/src/diff_sidebar.rs` (drop `UNFOLDED_WIDTH`), `crates/core/src/ui_state.rs` (drop `SIDEBAR_MAX_WIDTH`, `clamp_sidebar_width`), `docs/UI.md`.
- Test: `crates/app/src/panel_sides.rs`, `crates/app/src/e2e/panels.rs`, the `stretched` tests in `app.rs`.

## Interfaces
Consumes: `Share`, `limit`, `fits`, `opened`, `closed`, `dragged`, `drawn`, `PanelWidths` (SP-27); `dragged_width`.

Produces:
```rust
pub fn arrange(sides: &PanelSides, bar: Option<f32>, open: &[(Panel, Share)], window: f32) -> Columns;
pub fn even(open: &[(Panel, Share)], limit: f32) -> Vec<(Panel, Share)>; // panel_sides.rs
struct Drag { panel: Panel, over: f32 }                                  // app.rs
fn stretched(raw: f32, max: f32) -> (f32, f32);                          // min is SIDEBAR_MIN_WIDTH
```

## Behaviour
- `arrange` shows the newest `fits(...)` open panels, on whichever side, at their `drawn` widths; the rest return when they fit. `widest` goes.
- `Panel::divider()` is 4 for all four panels; Todo and Ghosts get handles `todo-divider`, `ghosts-divider`.
- Opening a panel that was closed calls `opened` with its stored `had` as `saved`, over the open panels in `panel_order`, with `limit` for the number that fit. Closing calls `closed` over the shown panels. A panel already open, or one hidden for room and asked for again, only moves to the newest. Panels open at start use their stored shares.
- One `Option<Drag>` replaces `sidebar_drag`, `diff_drag`, `sidebar_over`, `diff_over`. The neighbour is the next column towards the terminals on the same side. The rubber band stretches past 200 or the most `dragged` allows, the neighbour giving the same amount back, and springs back with `settle` (one id per panel).
- Widths are saved once, when a drag, a double-click, an open or a close ends, in the background like `save_muted`.
- Double-click on a handle: `even` gives each shown panel `min(max(sum, 300 * n), limit) / n`; `had = max(had, width)`.
- Each handle is a tab stop named "Resize <panel>": Left and Right move it 16 px, Enter shares evenly; focus is visible.
- Unfolding a file changes no width: `diff_width`, `diff_unfolded` and the unfold observer's bump go. `is_unfolded` stays.

## Tests
- `diff_and_tickets_share_the_half` (R-P2), e2e, `Harness::sized("panel-share", 1920.0)`: close Tickets, open Diff, drag to 960; open Tickets: 480, 480; open Todo: 320 each; close Todo: 480, 480; close Tickets: Diff 960.
- `panels_never_take_more_than_half` (R-P1), e2e: at 1920, 1200 and 900, with 1 to 4 panels opened, default and mirrored sides: the panel widths sum to at most `limit(window, 68.0, shown) + 0.5`, shown is `min(opened, fits)` (1920 -> 4, 1200 -> 3, 900 -> 1), the terminals keep 480.
- `a_handle_between_two_keeps_their_sum` (R-P2), e2e, 1920: Diff and Tickets on one side, Todo closed, 300 each; drag Tickets to 400: 400 and 200; drag to 900: still 400 and 200, the pair's sum 600.
- `one_panel_stops_at_half` (R-P1), e2e, 1920: a lone Tickets dragged to 1800 is 960 after release, and `PanelWidths::load` gives `"tickets"` (960, 960).
- `a_smaller_window_draws_smaller_and_keeps_the_widths` (R-P4), e2e: after the previous drag, resize to 1200: 600 drawn, the file still (960, 960); resize to 1920: 960.
- `todo_and_ghosts_resize_like_the_rest` (R-P1), e2e, 2200: drag each to 420 -> 420.
- `a_double_click_shares_evenly` (R-P2), e2e, 1920: Diff and Tickets at 700 and 260 share 960 as 480 each.
- `the_oldest_panel_makes_room_and_comes_back` (R-P1), `panel_sides.rs`: window 1000, bar 68, Tickets then Diff then Todo, all 300: two shown (Diff, Todo) at 222; window 1920: all three at 300.

## Steps
- [ ] Rewrite the old `arrange` and `widest` unit tests for the new rule; write test 8.
- [ ] Change `arrange`, `divider` and add `even`. Check: `panel_sides` tests pass.
- [ ] Hold `PanelWidths` in `AppView`; wire opening, closing and `columns`; remove SP-27's `allow(dead_code)` marks and both `WIDTH` column constants (Todo's drag preview keeps its own).
- [ ] Replace the drag state, add handles, keys and double-click, then delete the 640 constants.
- [ ] In `the_older_panel_gives_way_in_a_narrow_window_and_comes_back`, change 1000 to 900 (two panels now fit in 1000). Write tests 1 to 7.
- [ ] Update docs/UI.md: dividers on all four panels, the half-window rule, keys, double-click.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass. Screenshot baselines that change are listed in the report.

## Gate
Standard.

## Report
Standard.

## Out of scope
- Long diff lines and wrap (SP-29); the Ghosts header (SP-36); the Session bar's width.

## Stop and report when
Standard.
