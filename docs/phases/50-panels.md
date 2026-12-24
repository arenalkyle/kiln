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

### Decisions (50.1)
- When the side of the panel just opened has no other, the panel opened longest ago on the other side closes.
- The panel opened last is never closed: alone and still too wide, it is drawn down to 200 px; its remembered width stays.
- A panel closed for room shows its button as off; pressing it brings it up and another gives way.
- The order of opening is kept over a restart (`panel_order` in `ui.json`).
- A handle stops where the terminals would get less than 480 px.
- An unfolded diff widens as before, to at most 60% of the window, and counts as opened last when it unfolds: others give way, and alone it is capped so the terminals keep 480 px.
- A panel closed for room is hidden to itself too, so it stops polling at the open rate; one holding the keyboard passes it to the active terminal.
- The Todo panel is revealed from the edge of its side.
- The Session bar stays on the left whatever `panel_sides.sessions` says, until 50.2; its width is read as drawn.

## 50.2 Session bar side and the Layout section (builder)
- Files: `crates/app/src/session_bar.rs`, `settings_view/sections/layout.rs`, `settings_view/preview.rs`, `crates/app/src/app.rs`, `docs/UI.md`.
- The Session bar can be on the right too, in detached windows as well; popovers open towards the middle.
- Layout section: Left or Right for each panel, with the preview showing all of them at once. It applies on Save.
- Tests: popover and menu positions on both sides at the smallest window size; screenshots of all left, all right and the default.

### Decisions (50.2)
- The Layout section has a Left and a Right button for each of the five panels, Ghosts included, though its slot is empty until 59.1.
- The preview for this setting draws every panel open on its side, whether or not it is open or Tickets are on.
- Every window reads the Session bar's side from the saved settings; `terminal_window.rs` places the detached window's bar, its empty-pane words and the card panel opened from the bar.
