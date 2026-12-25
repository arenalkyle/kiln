# 013: Side panels share up to half of the window
**Status:** decided
**Decision:** All open side panels together, left and right, may take up to 50% of the window. One panel alone can be dragged to 50%. Opening another splits the width in use evenly between the open ones; closing one gives its width to the rest up to the share they had. Dividers between panels on the same side move width between them; the total stays. The fixed 640 px limit goes. The terminal keeps its 480 px minimum, which wins in a window under 960 px; what no longer fits closes for room, as today. Unfolding a file never changes the Diff's width. Long lines scroll sideways inside the file, and a button in the Diff header wraps them; that choice is saved.
**Why:** Owner, first message (50%, "even splits", "these inner windows can expand between each other"), and round 4: 1a.
**Rejected:** Always wrap; always scroll.
**Affects:** SPEC.md R-P1 to R-P4; panel_sides.rs, app.rs (diff_width, stretched), ui_state.rs, diff_view.rs; ui.json gets a new version.
