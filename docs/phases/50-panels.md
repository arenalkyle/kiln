# Phase 50: Panel sides

Each panel can be on the left or the right. No free docking.

## 50.1 Side panels (builder)
- Files: new `crates/app/src/panel_sides.rs`, `crates/app/src/app.rs`, `terminal_window.rs`, `sidebar.rs`, `diff_sidebar.rs`, `todo_panel.rs`, `crates/core/src/ui_state.rs`, `e2e/panels.rs` (new).
- `panel_sides.rs`: from the settings and what is open, the order of columns, pure. Outermost first: Session bar, Tickets, diff, Todo, Ghosts, then the terminals. The same order mirrored on the right.
- Tickets, diff and Todo take their side from it: border, resize handle, reveal direction and keyboard order follow.
- Terminals keep at least 480 px. When opening a panel would go under that, the panel opened longest ago on that side closes, and comes back when there is room.
- Widths are kept per panel, not per side.
- A slot for the Ghosts panel is there and empty (59.1).
- Tests: every combination of sides gives each open panel once; the 480 px rule; dragging a handle on both sides.

## 50.2 Session bar side and the Layout section (builder)
- Files: `crates/app/src/session_bar.rs`, `settings_view/sections/layout.rs`, `settings_view/preview.rs`, `crates/app/src/app.rs`, `docs/UI.md`.
- The Session bar can be on the right too, in detached windows as well; popovers open towards the middle.
- Layout section: Left or Right for each panel, with the preview showing all of them at once. It applies on Save.
- Tests: popover and menu positions on both sides at the smallest window size; screenshots of all left, all right and the default.
