# SP-28 notes
- Widths live in `AppView::panel_widths` (ui.json `panel_widths`); `reshare` runs on open/close, `save_widths` writes in the background.
- `SidebarState::width` and `DiffSidebarState::width` are now only read to seed missing `panel_widths`.
- A divider is `handle(..)` in `AppView::column`; `resize` serves drag and arrow keys.
- SP-29: the diff no longer widens on unfold, so long lines are cut at the stored width (see linux/diff-sidebar.png).
- SP-36: the Ghosts column is as wide as its share (200 px up), no longer 320.
- macOS baselines diff-sidebar.png and todo.png are stale.
- Open: turning Tickets on or off in Settings skips `opened` and `closed`.
