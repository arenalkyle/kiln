---
id: SP-18
title: All new settings keys
kind: code
repo: kiln
model: haiku
depends_on: []
base_sha:
status: done
---
## Goal
Settings holds every new key this plan needs, with its default, its clamp, a round trip and a line in `docs/FORMATS.md`, and nothing else changes.

## Read first
Read only these parts. Decisions 031, 033 and 035; SPEC R-G3, R-B1 and R-B5.
- `crates/core/src/settings.rs:L54`: `font_size_in_range`, the pattern for the clamp.
> fn font_size_in_range<'de, D: serde::Deserializer<'de>>(
- `crates/core/src/settings.rs:L99`: `PanelSides`, the pattern for `TopBar`.
> /// `[panel_sides]`.
- `crates/core/src/settings.rs:L193`: `Models` and its default.
> /// `[models]`: the Claude model for each job.
- `crates/core/src/settings.rs:L307`: `RULES`, reject, restore. Every added key needs a rule.
> /// A value in the file that this build cannot use. A setting's value reads as the default, and
- `crates/core/src/settings.rs:L527`: `Settings` and `Default`.
> #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
- `crates/core/src/settings.rs:L965`: `EVERY_KEY` and the tests over added keys.
>     const EVERY_KEY: &str = r##"
- `crates/app/src/settings_view/registry.rs:L142`: `every_key_of_settings_has_one_row`.
>     fn every_key_of_settings_has_one_row() {
- `crates/app/src/settings_view/sections/layout.rs:L60`: a `Setting::hidden` row, the pattern.
>         Setting::hidden(
- `docs/FORMATS.md:L34`: the table of added keys.
> ### Keys added for Phases 45 to 64

## Files
- Modify: `crates/core/src/settings.rs`
- Modify (one `Setting::hidden` row each): `crates/app/src/settings_view/sections/accounts.rs`, `layout.rs`, `status_bar.rs`, `tickets.rs`, `ghosts.rs` in the same folder
- Modify: `crates/app/src/settings_view/registry.rs` (the `keys!` list only)
- Test: `crates/core/src/settings.rs`
- Docs: `docs/FORMATS.md`

## Interfaces
Produces, copied from PLAN.md:

```rust
pub first_account_name: String;            // "" = none
pub top_bar: TopBar;                       // [top_bar] order: Vec<String>, hidden: Vec<String>
pub status_bar_text: u32;                  // 12, clamped 11..=18 on load
pub result_cards: bool;                    // true; scratch_result_cards becomes an unknown, kept key
pub tree_pages: bool;                      // false
// Models::default().review == "haiku"
```

Decided here:
- `pub struct TopBar { pub order: Vec<String>, pub hidden: Vec<String>, #[serde(flatten)] pub extra: toml::Table }`, `#[serde(default)]`, derives of `PanelSides` plus `Default`.
- `status_bar_text` is read by a `deserialize_with` function `status_text_in_range`: an integer is clamped to 11..=18. Its rule accepts any integer, so an out-of-range number is clamped and not reported; anything else is unusable, reads as 12 and is kept.
- Rules: `first_account_name` a string, `status_bar_text` an integer, `result_cards` and `tree_pages` a bool, `top_bar` a table, `top_bar.order` and `top_bar.hidden` arrays, their `[]` entries strings.
- `scratch_result_cards` stays a field, unchanged. SP-39 removes it with its readers; from then on it is the unknown, kept key.
- Hidden rows, as `Setting::hidden(key, name, description, default, Part::Text)`:
  - accounts: `"first_account_name", "First account name", "The name shown for your own login.", "None"`
  - layout: `"top_bar", "Top bar", "The order of the top bar's buttons and which are hidden.", "All shown"`
  - status_bar: `"status_bar_text", "Status bar text size", "The size of the status bar's text, 11 to 18 px.", "12"`
  - tickets: `"result_cards", "Result cards", "Cards are raised when work is done.", "On"`
  - ghosts: `"tree_pages", "A page for each Ghost tree", "Saves a page when a Ghost tree is done.", "Off"`

## Tests
In `crates/core/src/settings.rs`:
- `the_new_keys_have_their_defaults` (R-G3): `Settings::default()` gives `first_account_name == ""`, `top_bar.order` and `top_bar.hidden` empty, `status_bar_text == 12`, `result_cards == true`, `tree_pages == false`, `models.review == "haiku"`, `models.build == "sonnet"`.
- `the_new_keys_make_a_round_trip` (R-B1): load `first_account_name = "Home"`, `status_bar_text = 14`, `result_cards = false`, `tree_pages = true` and `[top_bar]` with `order = ["ghosts", "bogus"]`, `hidden = ["todo"]`, `later = 1`; save and load again: the same values, and `top_bar.extra["later"]` is 1.
- `status_bar_text_is_clamped` (R-B5): the values 5, -3, 18 and 40 load as 11, 11, 18 and 18, with no unusable key.
- `a_status_bar_text_that_is_not_a_whole_number_reads_as_12` (R-B5): `status_bar_text = 14.5` gives 12, `unusable_keys() == ["status_bar_text"]`, and the saved text still holds `14.5`.
- `a_written_review_model_is_kept` (R-G3): `[models]` with `review = "sonnet"` loads as `"sonnet"`.
- `the_old_scratch_result_cards_key_leaves_result_cards_on` (row 035): `scratch_result_cards = true` gives `result_cards == true`.

## Steps
- [ ] Write the tests, and add each new key with a non-default value to `EVERY_KEY` (top-level keys before the first table, plus `[top_bar]`); see them fail.
- [ ] Add `TopBar`, the fields, defaults, clamp and rules; change the `review` default; `cargo nextest run -p kiln-core -j 4` passes.
- [ ] Add the five hidden rows and the five names in `keys!`; `every_key_of_settings_has_one_row` passes.
- [ ] Add the keys to the table in `docs/FORMATS.md` and change the `review` default in its `models` row to `"haiku"`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- Anything that reads the new keys: account names (SP-20), top bar (SP-23), status bar size (SP-25), result cards (SP-39), tree pages (SP-44).
- Visible Settings controls: the sub-plan that adds one replaces the hidden row, it does not add a second.
- Removing `summary_command` (SP-19).

## Stop and report when
Standard.
