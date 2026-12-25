# Findings 04b: Diff expand, rows and tests

## Diff expand

- Clicking a file toggles it in `unfolded` and rebuilds the list. **Evidence:** `crates/app/src/diff_sidebar.rs:L439`
> pub fn toggle_file(&mut self, root: &Path, path: &str, cx: &mut Context<Self>) {

- The unfolded Diff width is the larger of the saved width and 60% of the window. **Evidence:** `crates/app/src/app.rs:L525`
> saved.max(UNFOLDED_WIDTH.min(self.window_width * 0.6))

- `UNFOLDED_WIDTH` is 720 px, above the 640 px side panel maximum. **Evidence:** `crates/app/src/diff_sidebar.rs:L44`
> pub const UNFOLDED_WIDTH: f32 = 720.0;

## Rows

- Unfolded rows are built by `patch_row`. **Evidence:** `crates/app/src/diff_view.rs:L102`
> pub(crate) fn patch_row(

## Tests

- The e2e tests drag the panel handles and check widths. **Evidence:** `crates/app/src/e2e/panels.rs:L90`
> fn a_handle_resizes_its_panel_on_either_side() {

- A helper drags a named panel to a width in the e2e tests. **Evidence:** `crates/app/src/e2e/panels.rs:L67`
> fn resize_panel(h: &mut Harness, panel: Panel, to: f32) {

## Unverified

What causes a Diff to go beyond its bounds? The 720 px unfolded width and the `max(saved)` term are candidates; a run is needed to confirm.

Is there a horizontal scroll in the Diff panel? Not found by search of `diff_sidebar.rs`.

Is there a test for long Diff lines, or for an even split of two or three open panels? None found.
