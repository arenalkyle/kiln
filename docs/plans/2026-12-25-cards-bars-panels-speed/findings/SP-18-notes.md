# SP-18 notes

- Added to `Settings`: `top_bar` (`TopBar`), `first_account_name`, `status_bar_text` (clamped 11..=18), `result_cards`, `tree_pages`; `models.review` default is now `haiku`.
- Rules added for each key; `status_bar_text` rule accepts any integer, so a non-integer is rejected and kept.
- Five hidden rows added (accounts, layout, status_bar, tickets, ghosts) and five names in `keys!`.
- `docs/FORMATS.md`: five rows added, `review` default changed to `"haiku"`.
- `scratch_result_cards` is unchanged and still read, as the spec says.
- `crates/app/src/settings_view.rs` was not touched.
