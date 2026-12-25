---
id: SP-27
title: "Panel widths: rules and saving"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: todo
---
## Goal
Pure functions decide every panel's width under decisions 013 and 032, and ui.json version 6 keeps the widths and the Diff wrap choice.

## Read first
Read only these sections.
- SPEC.md R-P1, R-P2, R-P4 (grep them); decisions 013, 032; the SP-27 lines under "Interfaces" in PLAN.md.
- `crates/app/src/panel_sides.rs` (L7-59) (constants, `Panel`, `name`) and `crates/app/src/panel_sides.rs` (L174-200).
- `crates/core/src/ui_state.rs` (L16-126) and `crates/core/src/ui_state.rs` (L312-364); tests at `crates/core/src/ui_state.rs` (L393-559).
- docs/FORMATS.md "UI state file" (grep the heading).
- Pattern: `load_split_diff` and `save_split_diff`.

## Files
- Modify: `crates/app/src/panel_sides.rs`, `crates/core/src/ui_state.rs`, `docs/FORMATS.md`.
- Test: the same two source files.

## Interfaces
Produces, exactly as PLAN.md has them:
```rust
pub struct Share { pub width: f32, pub had: f32 }
pub fn limit(window: f32, bar: f32, panels: usize) -> f32;
pub fn opened(open: &[(Panel, Share)], new: Panel, saved: f32, limit: f32) -> Vec<(Panel, Share)>;
pub fn closed(open: &[(Panel, Share)], gone: Panel) -> Vec<(Panel, Share)>;
pub fn dragged(open: &[(Panel, Share)], panel: Panel, neighbour: Option<Panel>, to: f32, limit: f32) -> Vec<(Panel, Share)>;
pub fn drawn(open: &[(Panel, Share)], limit: f32) -> Vec<(Panel, f32)>;   // scaled down, saved widths untouched
pub struct PanelWidths(pub BTreeMap<String, (f32, f32)>);    // ui.json "panel_widths": name -> [width, had]
pub fn load_diff_wrap(dirs: &Dirs) -> bool; pub fn save_diff_wrap(dirs: &Dirs, wrap: bool) -> Result<()>;
```
Also produces:
```rust
pub fn fits(window: f32, bar: f32, open: usize) -> usize;
impl PanelWidths { pub fn load(dirs: &Dirs) -> Self; pub fn save(&self, dirs: &Dirs) -> Result<()>; }
```

## Rules
Lists are oldest opened first; every function keeps that order.
- `limit`: `min(window / 2, window - bar - TERMINAL_MIN - DIVIDER * panels)`.
- `fits`: the largest `k <= open` with `200 * k <= limit(window, bar, k)`, and never less than 1 when `open > 0`.
- `opened`: the new panel goes last. Leave the oldest out of the share, untouched, while `limit / sharing < 200`. A panel sharing with nobody gets `width = had = max(saved, 200)`. Otherwise each gets `min(max(sum of the other sharers' widths, 300 * sharing), limit) / sharing`; an old panel's `had` becomes `max(had, its old width)`, the new one's `max(saved, its width)`.
- `closed`: the freed width goes evenly to the rest, each up to its `had`, leftovers shared again; nothing shrinks, `had` stays.
- `drawn`: a sum within `limit` gives each `max(width, 200)`. Otherwise scale in proportion, hold at 200 any that fall below it and rescale the others into what is left.
- `dragged`: every panel first takes its `drawn` width. With a neighbour, `panel = clamp(to, 200, pair - 200)`, the neighbour gets the rest, both `had` follow. Without one, `panel = clamp(to, 200, max(limit - others, 200))` and its `had` follows. A non-finite `to`, an absent panel or a pair under 400 returns `open` unchanged.
- `PanelWidths::load` always has `"tickets"`, `"diff"`, `"todo"`, `"ghosts"`. A missing or non-finite entry is `[w, w]`, `w` from `sidebar.width` (300), `diff_sidebar.width` (360), 320, 320.

## Tests
- `half_the_window_or_what_the_terminals_leave` (R-P1): bar 68, panels 1 to 4: window 1920 gives 960 four times; 1200 gives 600 four times; 900 gives 348, 344, 340, 336. `fits` with 4 open: 1920 -> 4, 1200 -> 3, 900 -> 1; with 1 open at 480 -> 1.
- `opening_shares_and_closing_gives_back` (R-P2), limit 960, `(width, had)`: Diff (960,960), open Tickets saved 300 -> (480,960), (480,480); open Todo saved 320 -> (320,960), (320,480), (320,320); close Todo -> (480,960), (480,480); close Tickets -> Diff (960,960).
- `two_narrow_panels_share_the_floor` (R-P2), limit 960: Diff (360,360) and Tickets saved 300 -> (300,360), (300,300); close Tickets -> Diff (360,360); close Diff instead -> Tickets (300,300).
- `the_oldest_keeps_its_width_when_it_cannot_share` (R-P1), limit 600: from Diff (360,360) open Tickets, Todo, Ghosts in turn (saved 300, 320, 320): after two 300, 300; after three 200 each; after four Diff stays (200,360) and the other three are 200.
- `a_drag_keeps_the_pair_or_stops_at_the_limit` (R-P2), limit 960, Diff and Tickets 480 each, dragging Tickets with neighbour Diff: to 600 -> Tickets 600, Diff 360; to 900 -> 760, 200. Without neighbour, Diff to 700 -> 480; a lone 360 to 2000 -> 960.
- `a_smaller_window_draws_in_proportion` (R-P4), limit 600: (480, 480) -> 300, 300; (200, 600) -> 200, 400; lone 640 -> 600; saved (600, 600) dragged with neighbour to 350 -> 350, 250.
- `older_ui_files_load_and_keep_a_wide_panel` (R-P4), `ui_state.rs`: for versions 1 to 5, each shaped as the existing upgrade tests have it, with a Tickets width of 640, `load` gives `"tickets"` (640, 640); with no file the four defaults.
- `widths_and_wrap_survive_a_restart` (R-P4), `ui_state.rs`: save Diff (960, 1200) and wrap `true`; both load back, the file says version 6; `load_diff_wrap` without a file is `false`.

## Steps
- [ ] Write the six `panel_sides` tests, then `Share`, `limit`, `fits`, `opened`, `closed`, `dragged`, `drawn` until they pass. Mark items the app does not call yet `#[allow(dead_code)]`; SP-28 removes the marks.
- [ ] Write the two `ui_state` tests. Set `UI_STATE_VERSION` to 6 and add `PanelWidths` and the wrap pair.
- [ ] Reading and writing a panel width no longer caps at 640 (keep the 200 floor and the default for non-finite values). Keep `SIDEBAR_MAX_WIDTH` and `clamp_sidebar_width` for `app.rs`; SP-28 deletes them.
- [ ] Update the existing tests: 5000 stays 5000, 9999 stays 9999, the "newer version" case uses 7.
- [ ] Update FORMATS.md: version 6, `panel_widths`, `diff_wrap`, no upper clamp.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- `arrange`, `divider`, `dragged_width` and every view: the window is SP-28, the wrap button SP-29.

## Stop and report when
Standard.
