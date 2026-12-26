# SP-26 notes
- Done: all code, the 7 listed tests, docs (67ec800). Nothing half-done. Screenshot baselines unchanged.
- Full check on 67ec800: build, clippy, fmt, smoke pass; test 2034 pass, 4 fail (`e2e::cards`), 5 skipped. Windows clippy passes.
- The 4 failures are SP-43's test-first commit 57367db, merged with its branch; the fix eae77f9 is not merged. Merge it, then rerun.
- Choices: `bar_menu::on_menu` adds the right press and menu key to any element; top items are tab stops and their `ToolbarButton` is not; the card button is `cards`.
- `needs_you` has entries but no element of its own on the bar. Activity, running and card buttons keep the button's own tab stop.
- Untested: right click on either bar, the status bar menu, choosing a line in the drawn list, detached windows (and with the main window closed).
- Open: after Hide from a focused item the focus is not moved elsewhere. On Linux the empty title bar's right click now opens this list.
- `settings_view::open_section_of` is no longer test-only; `has_row` is.
