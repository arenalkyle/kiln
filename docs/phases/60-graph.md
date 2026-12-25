# Phase 60: Ticket graph

From the user's drawing: a parent, its sub-Tickets, who works on them, their repository and pull request.

| Colour | Meaning | Icon |
| --- | --- | --- |
| Grey | Not started, or blocked by another Ticket | circle, or a lock with that Ticket's number |
| Yellow | An agent works on it | Claude's logo |
| Blue | Stuck until you act | hand |
| Orange | Code done, waits for your review | pull request |
| Red | Failed | cross |
| Green | Merged or done | check |

The first that fits counts, from the bottom of this list: done, failed, blue, orange, yellow, grey. Colours are design tokens, checked in both themes, and always come with the icon and the word in the tooltip.

## 60.1 The graph in core, and the tree (builder)
- Files: new `crates/core/src/graph.rs`, new `crates/app/src/graph_tree.rs`, `crates/app/src/ghosts_panel.rs`, `crates/app/src/tokens.rs`, `e2e/graph.rs` (new).
- `graph.rs`, pure: from Tickets, dependencies, Sessions, Ghosts and pull requests, the nodes with status, and two kinds of edge: child of, blocked by. Ordinary Sessions count as agents too. Cycles are cut and marked.
- The Ghosts panel gets a second view, **Tree**: each parent with open work, its sub-Tickets indented to any depth, one line each: icon, ID, title, pull request number, the ID that blocks it. It folds; finished branches start folded.
- A press grows the node in place: repository, pull request and checks, cost per stage, before and after pictures small, **Open Session**, **Pull request**, **Ticket**.
- Tests: each status and the order between them; a deep tree; a blocker in another tree; a cycle.

Decisions:
- `graph.rs` takes its own small inputs for Sessions, Ghosts and pull requests; the app maps what it has onto them.
- A Session counts while it has not ended. A pull request closed without a merge changes nothing.
- A cycle is cut per kind of edge: a parent blocked by its own child is not a cycle.
- A blocker that is not among the Tickets holds nothing back, as for Ready.
- Blue counts before orange, as the sentence under the table orders them.
- A Ghost queued or stopped between two steps has no agent on its Ticket.
- A pull request card outweighs the run's own word on the same pull request.
- "Cost" per stage is tokens, as in the Ghosts panel; only Ghosts have stages.
- Indentation stops growing at ten levels, so that a deep line keeps room for its title.
- The tree is read again at most every 3 s, and only while it is drawn.

60.2:
- **Open as graph** is a button of a grown line or box of a parent.
- The tab draws one Ticket and what is below it; a blocker outside is named in its box, without a line.
- Sub-Tickets of one parent stand side by side, so parent lines never cross; they are ordered to lessen crossings of blocker lines.
- Zoom is 25 to 200 %, **all of it** may go lower; details show at 100 % and above, and growing below that brings the zoom to 100 %.
- Zoom and position are not remembered; the tab is.
- Edges cut to break a cycle are not drawn; the box says "In a cycle".
- Only boxes in view are drawn, with the focused box, its neighbours and grown ones; the test bounds that count instead of timing a frame. A screen reader meets the drawn boxes, and the arrow keys reach the rest.

## 60.2 The full graph in a tab (builder)
- Files: new `crates/app/src/graph_view.rs`, new `crates/core/src/graph/layout.rs`, `crates/core/src/layout.rs`, `crates/core/src/ui_state.rs`, `crates/app/src/terminal_window.rs`, `e2e/graph.rs`, `docs/UI.md`.
- **Open as graph** on a parent opens a tab: the parent on top, a row of boxes per level, lines from parent to child, dashed lines with an arrow from a blocker to what it blocks. A badge on the corner shows the icon.
- `graph/layout.rs`: places by levels and orders each row so that few lines cross, pure and the same for the same input, so boxes do not jump when a status changes. A new box comes in with the mask, and the others glide.
- Move by dragging and by scrolling, zoom with Ctrl+wheel and `+`, `-`, `0` for all of it. Arrow keys go from box to box, Enter grows one. Growing pushes the boxes below down and nothing sideways.
- A pull request's box stands under its Ticket with repository and number.
- The tab is remembered over a restart like other tabs.
- Tests: no two boxes overlap (property test); 200 Tickets drawn within one frame; screen reader order; screenshots in both themes.
- Done when: the user's drawing, entered as Tickets, looks like the drawing.
