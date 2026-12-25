---
id: SP-11
title: "Graph view: rows 1 to 7"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: todo
---
## Goal
A graph tab never hides what it calls open, scales it, keeps keyboard focus in view and draws blocker lines around boxes.

## Read first
Read only these sections. SPEC R-M1 and R-M2, decision 018, rows 1 to 7 of `findings/06e`. Pattern to follow: the e2e test `a_parent_opens_as_a_graph_tab`.
Each citation below is where a section starts: read that whole function, block or heading section, no more.
- `crates/app/src/graph_view.rs:L31-31`
> const MAX_ZOOM: f32 = 2.0;
- `crates/app/src/graph_view.rs:L73-73`
> pub struct GraphView {
- `crates/app/src/graph_view.rs:L172-172`
>     fn zoom_at(&mut self, zoom: f32, at: (f32, f32), cx: &mut Context<Self>) {
- `crates/app/src/graph_view.rs:L351-351`
>     fn node_box(
- `crates/app/src/graph_view.rs:L492-492`
>     fn details(&self, node: &Node, z: f32, cx: &mut Context<Self>) -> gpui::Div {
- `crates/app/src/graph_view.rs:L550-550`
> fn paint_lines(
- `crates/app/src/graph_view.rs:L628-628`
> impl Render for GraphView {
- `crates/app/src/graph_view.rs:L789-789`
> #[cfg(test)]
- `crates/app/src/graph_tree.rs:L452-452`
>     pub(crate) fn details(
- `crates/core/src/graph/layout.rs:L11-11`
> pub const BOX_WIDTH: f32 = 240.0;
- `crates/core/src/graph/layout.rs:L222-222`
> pub fn place(graph: &Graph, root: &TicketId, grown: impl Fn(&TicketId) -> f32) -> Placement {
- `crates/core/src/graph/layout.rs:L310-310`
> #[cfg(test)]
- `crates/app/src/e2e/graph.rs:L20-20`
> #[test]
- `crates/app/src/e2e/graph.rs:L118-118`
> #[test]
- `crates/app/src/e2e/graph.rs:L225-225`
> #[test]
- `crates/app/src/e2e/restore.rs:L47-47`
> /// The app again over the same folders, as after a restart.
- `crates/app/src/e2e/bar.rs:L140-140`
>     let from = row(file).center();
- `docs/UI.md:L87-87`
> ## Graph tabs

## Files
- Modify: `crates/app/src/graph_view.rs`, `crates/app/src/graph_tree.rs`, `crates/core/src/graph/layout.rs`, `docs/UI.md` (Graph tabs)
- Test: `crates/app/src/e2e/graph.rs`, `crates/core/src/graph/layout.rs`; `restart` in `crates/app/src/e2e/restore.rs` becomes `pub(super)`

## Interfaces
Consumes: nothing from other sub-plans. Produces, for SP-12 and this unit:
- `GraphTree::details(node, cards, as_graph, zoom: f32, cx)` (keep the other parameters as they are); the Ghosts panel tree passes `1.0`.
- `pub struct Slot { pub level: usize, pub x: f32, pub y: f32, pub height: f32 }` and `pub fn blocker_path(boxes: &[Slot], from: usize, to: usize) -> Vec<(f32, f32)>` in `layout.rs`.
- Private in `GraphView`: `frames: HashMap<TicketId, FocusHandle>`, `last_focused: Option<TicketId>`.
- Test accessors: `expanded(&TicketId, cx) -> bool`, `shows(&TicketId) -> bool` (the box's whole width is inside the view), `pan() -> (f32, f32)`.

## Tests
`crates/app/src/e2e/graph.rs`, except the two layout tests in `crates/core/src/graph/layout.rs`.
- `a_box_hidden_by_zoom_opens_on_the_next_press` (row 1): grow `kiln-1.2` with Enter, press `-`: `expanded` is `false`; Enter again: `is_grown` is `true` and `zoom()` is `1.0` (today `false` and about `0.833`).
- `grown_details_scale_with_the_zoom` (row 2): grow a box, note its spot height `h1`, press `+` twice (zoom `1.44`) and wait: the spot height is within `3.0` of `h1` (today `h1 / 1.44`).
- `arrows_move_from_a_button_inside_a_box` (row 3): grow `kiln-1.2`, press `tab`, then `right`: `focused_box` is `Some("kiln-1.3")` (today `"kiln-1"`).
- `tab_brings_an_offscreen_box_into_view` (row 4): 200-ticket graph, press `down` twice, then `tab` 15 times: `focused_box` is `Some("kiln-1.16")` and `shows` it is `true` (today `false`).
- `a_blocker_line_runs_between_the_boxes` (row 5): slots (level, x, y, height) `(0,132,0,68)`, `(1,0,116,68)`, `(1,264,116,68)`, `(2,0,232,68)`. Path 0 to 3 is `(312,68) (312,104) (-12,104) (-12,220) (60,220) (60,232)`; path 3 to 0 is `(180,232) (180,220) (252,220) (252,104) (192,104) (192,68)`. Same row: boxes at x `0`, `264`, `528`, y `116`, heights `68`, `250`, `68`; path 0 to 2 is `(180,184) (180,378) (588,378) (588,184)` (today the line is at y `196`).
- `a_graph_tab_comes_back_with_its_pull_request_box` (row 6): raise a PR card on `kiln-1.1` as `the_tree_lists_folds_and_grows` does: the spot y of `kiln-1.1.1` is `264.0`; after `restart`, the focused tab's `spec.graph` is `Some("kiln-1")`.
- `dragging_and_scrolling_move_the_graph` (row 6): from pan `(x0, 24.0)`, drag an empty spot by `(50, 30)`: pan `(x0 + 50, 54.0)`; scroll by pixels `(40, 25)`: `(x0 + 90, 79.0)`.
- `two_hundred_tickets_are_placed_in_a_bounded_number_of_passes` (row 7): the graph of the old timing test gives `200` boxes and at most `18` calls of `columns()`.

## Steps
Root causes:
- Row 1: below 100% the details are hidden while `tree.open` keeps the Ticket, so the box claims to be expanded and Enter closes it unseen.
- Row 2: `details` uses fixed pixel sizes and never gets the zoom.
- Row 3: `focused()` matches only the head handles, so focus on a button in the details reads as none and arrows jump to the first box.
- Row 4: only arrow keys call `reveal`.
- Row 5: `paint_lines` draws blocker lines without looking at the other boxes.
- Row 7: the test measures wall-clock time.

- [ ] Write the row 1 test with the `expanded` accessor returning today's value; see it fail. Then `expanded = zoom >= 1.0 && is_grown` (also for `aria_expanded`), and `toggle` on a grown box below 100% only zooms to 1.
- [ ] Row 2 test red. Scale text, padding, gap, picture width, button height and icons by `zoom`; a button's label is a child with the scaled text size plus `accessibility_label`. At zoom 1.0 every size is as today, so the existing screenshots do not change.
- [ ] Row 3 test red. Track a non-tab-stop handle on each box's details wrapper; `focused()` also checks `contains_focused`.
- [ ] Row 4 test red. In render, when the focused box differs from `last_focused` and `window.last_input_was_keyboard()`, call `reveal`; a mouse press never pans.
- [ ] Row 5: add `blocker_path` returning today's points, see the test fail, then route it. A blocker above: start at the bottom of `from` at three quarters of its width, end at the top of `to` at one quarter. A lane is `ROW_GAP / 4` above a row. To cross a row in between, use the free x nearest the end, among the end x itself and `COLUMN_GAP / 2` outside each box edge. A blocker below: the same path from the upper box, reversed. Same row: run `ROW_GAP / 4` under the tallest box of the row. Drop repeated points. `paint_lines` draws it, arrow on the last segment.
- [ ] Row 6: add the two tests. They describe behaviour that works and pass at once; say so in the report.
- [ ] Row 7: replace the timing test with the count (a `cfg(test)` thread-local counter) and remove the unused `std::time` import. It passes at once; say so.
- [ ] Add to `docs/UI.md` Graph tabs: details scale with the zoom, below 100% they are hidden and a press zooms back, Tab pans to the focused box, blocker lines run in the gaps.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Rows 75 and 77 to 80 (SP-12). Parent-child lines and box placement stay as they are.

## Stop and report when
Standard.
