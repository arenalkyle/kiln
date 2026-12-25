# 033: Details of the two bars and the start box
**Status:** decided
**Decision:** Top bar: a drag starts after 4 px, the others make room, Escape cancels. The Ghosts button shows by default, also with Ghosts off; Tickets stays bound to the Tickets setting. Right-click lists: Hide, the item's own settings (toggles in place, the rest opens the right Settings page), then every item with a check mark. The status bar's text is 12 px by default; height, icons and meters scale with text / 12. Dragging its top edge snaps to whole pixels, and a double-click resets it. The box opens with Ctrl+Shift+K (Cmd+Shift+K on macOS), for Claude, and starts nothing by itself. In a narrow window the fresh-Session suggestion shrinks to its icon instead of hiding items (row 51).
**Why:** One gesture, one result, and every change can be undone where it was made. Decided by: delegated to the planner (owner, 2026-12-25: "you decide the questions for the rest. UX in mind.").
**Rejected:** A separate edit mode; free fractional sizes.
**Affects:** SPEC.md R-B1 to R-B6, R-S1, R-G4.
