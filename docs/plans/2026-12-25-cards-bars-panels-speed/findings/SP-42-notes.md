# SP-42 notes

- `result_view.rs`: `result_view`, plus `changed_lines` and `number_lines` for a part's `Content`. `ResultView.diff` (files > 0) and `CardView.part_open` were added to the listed fields.
- Picture `file`s in `ResultView` are full paths from `picture_path`; a name it refuses is cut to its file name, so it is never loaded.
- `cards_panel/result.rs`: `boxed`, `ticket_link`, `box_label`, `state_of`; `render_card` returns there when `v.result` is some.
- An open result card has no "Open" or "Show full": the Ticket link and the whole message replace them.
- Result cards are never `expandable`; the `results` smoke scenario now checks `result.message`.
- No screenshot shows a result card, so no baseline changed. Parts, pictures, Cost and Checks boxes are not drawn by any test.
