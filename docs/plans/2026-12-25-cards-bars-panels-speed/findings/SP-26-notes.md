# SP-26 notes
- Done: all code, the 7 listed tests, docs (67ec800). Nothing half-done. Screenshot baselines unchanged.
- The 4 `e2e::cards` failures of 67ec800 came from the missing SP-43 fix, now merged.
- Fixed after review: a choice in a bar's list is taken over by an open Settings page (`take_bar_choice`), so its Save no longer reverts it.
- Choices: `bar_menu::on_menu` adds the right press and menu key to any element; top items are tab stops and their `ToolbarButton` is not; the card button is `cards`.
- `needs_you` has entries but no element of its own on the bar. Activity, running and card buttons keep the button's own tab stop.
- Untested: right click on either bar, the status bar menu, choosing a line in the drawn list, detached windows (and with the main window closed).
- Open: after Hide from a focused item the focus is not moved elsewhere. On Linux the empty title bar's right click now opens this list.
- `settings_view::open_section_of` is no longer test-only; `has_row` is.
