# SP-32 notes

- `usage_panel::table(report)` and `by_account(report, names, further)` no longer take a Session-number closure; the panel has no Session rows.
- Groups are read in `load_groups` in the same background task as Changes, so both arrive together on each opening.
- Group costs are list prices (SP-31); the model table's cost stays the one Claude Code reports, so a row can show a cost in one and a dash in the other.
- Each scroll area made at one call site needs `.overflow_y_scrollbar().id(..)`, else they share one scroll position.
- No screenshot baseline shows the open usage panel.
