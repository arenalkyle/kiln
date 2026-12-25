# SP-18 notes

- Added to `Settings`: `top_bar` (`TopBar`), `first_account_name`, `status_bar_text` (clamped 11..=18), `result_cards`, `tree_pages`; `models.review` default is now `haiku`.
- Rules added for each key; `status_bar_text` rule accepts any integer, so a non-integer is rejected and kept.
- Five hidden rows added (accounts, layout, status_bar, tickets, ghosts) and five names in `keys!`.
- `docs/FORMATS.md`: five rows added, `review` default changed to `"haiku"`.
- Open: `kit::tests::the_written_kit_is_what_the_build_holds` fails. `crates/core/kit/agents/reviewer.md` embeds `model: sonnet`, and `kit.rs:76` writes `models.review`, so the default kit is no longer "as built". Fix needs a decision: change the embedded file to haiku (outside SP-18 Files) or accept the hashed kit dir.
- `scratch_result_cards` is unchanged and still read, as the spec says.
- `crates/app/src/settings_view.rs` was not touched.
