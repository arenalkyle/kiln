# Minors, batch E: graph-tree

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: graph_view.rs, graph_tree.rs, core/src/graph/layout.rs, e2e/graph.rs. Clash: 79 reads cards from the area; may touch the cards_panel/ redesign.

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 1 | 60.2 grown box hidden below 100% but stays expanded | open | app/src/graph_view.rs:494, :268-278 | small | S | graph_view.rs |
| 2 | 60.2 grown details do not scale above 100% | open (read; no zoom is passed) | app/src/graph_view.rs:492-543 | small | M | graph_view.rs, graph_tree.rs |
| 3 | 60.2 arrow from a button in a grown box jumps to root | open | app/src/graph_view.rs:237-241, :258-265 | small | S | graph_view.rs |
| 4 | 60.2 Tab goes to an off-screen box, no scroll | open | app/src/graph_view.rs:208, :248 | small | S | graph_view.rs |
| 5 | 60.2 blocker lines run behind boxes | open (read) | app/src/graph_view.rs:560-620 | small | M | graph_view.rs, core/src/graph/layout.rs |
| 6 | 60.2 no tests for restore, drag, scroll, PR box | open (no drag, scroll or restore test) | app/src/e2e/graph.rs:21,119,226,283 | small | M | e2e/graph.rs |
| 7 | 60.2 layout test uses wall-clock time (also the Flaky entry) | open | core/src/graph/layout.rs:446-452 | small | S | layout.rs |
| 75 | 60.1 folding flips when a branch finishes | open for branches the user never chose (chosen ones hold) | app/src/graph_tree.rs:220-232 | small | S | graph_tree.rs |
| 77 | 60.1 tree rebuilds all rows each frame | open | app/src/graph_tree.rs:676-712 | small | M | graph_tree.rs |
| 78 | 60.1 Ticket button dead with Tickets off | open (read; no gate found) | app/src/graph_tree.rs:526 | small | S | graph_tree.rs |
| 79 | 60.1 the oldest card is used for a PR | open (read) | app/src/graph_tree.rs:151-170, :463 | small | S | graph_tree.rs |
| 80 | 60.1 chevrons have no screen-reader label naming the Ticket | open | app/src/graph_tree.rs:601-614 | small | S | graph_tree.rs |
