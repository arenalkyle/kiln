# SP-11 notes

- `GraphTree::details(node, cards, as_graph, zoom, cx)`; its buttons now use `accessibility_label` plus a scaled child, not `.label()`.
- `GraphView::focused_box(window, cx)` takes `cx`; focus inside a box's details counts as that box.
- gpui ignores an element's `tab_index` for a tracked handle: it needs `cx.focus_handle().tab_stop(true)`.
