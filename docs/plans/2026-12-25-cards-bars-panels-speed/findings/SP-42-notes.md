# SP-42 notes

- `result_view.rs`: `result_view`, plus `changed_lines` and `number_lines` for a part's `Content`. `ResultView.diff` (files > 0) and `CardView.part_open` were added to the listed fields.
- Picture `file`s in `ResultView` are full paths from `picture_path`; a name it refuses is cut to its file name, so it is never loaded.
- `PartRow.at` is the part's place in the record; `parts_open` holds it, so a part that sorts above does not move the unfolding. Past 20 parts the oldest are dropped and places shift.
- `message` leaves out a first line that equals the headline.
- Show Session is on any result card whose Session has a live card.
- `cards_panel/result.rs`: `boxed`, `ticket_link`, `box_label`, `state_of`; `render_card` returns there when `v.result` is some.
- An open result card has no "Open" or "Show full": the Ticket link and the whole message replace them.
- Result cards are never `expandable`; the `results` smoke scenario now checks `result.message`.
- No screenshot shows a result card, so no baseline changed. Parts, pictures, Cost and Checks boxes are not drawn by any test.
