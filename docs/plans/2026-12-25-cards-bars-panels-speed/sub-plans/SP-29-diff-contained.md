---
id: SP-29
title: Diff stays in its panel, wrap
kind: code
repo: kiln
model: sonnet
depends_on: [SP-28]
base_sha:
status: done
---
## Goal
A long line in an unfolded file stays inside the Diff panel, reached by scrolling sideways or shown whole with wrap on.

## Read first
Read only these sections.
- SPEC.md R-P3 (grep it); decision 013.
- `crates/app/src/diff_view.rs` (L35-69) (sizes, `shown_text`) and `crates/app/src/diff_view.rs` (L101-172) (`patch_row`).
- `crates/app/src/diff_sidebar.rs` (L47-124) (`Row`, `build_rows`), `crates/app/src/diff_sidebar.rs` (L405-447), `crates/app/src/diff_sidebar.rs` (L793-803), `crates/app/src/diff_sidebar.rs` (L835-900) (render and header).
- `crates/core/src/ui_state.rs`: grep `diff_wrap`.
- Pattern: `crates/app/src/e2e/shots.rs` (L166-195) and `crates/app/src/e2e/shots.rs` (L550-562) (a repository and an unfolded file).

## Files
- Modify: `crates/app/src/diff_sidebar.rs`, `crates/app/src/diff_view.rs`, `crates/app/Cargo.toml` (`unicode-width = "0.2"`, already in Cargo.lock; it gives wide characters two columns; say so in the commit body), `crates/app/src/e2e.rs` (the new module), `docs/UI.md`.
- Test: `crates/app/src/diff_sidebar.rs`, `crates/app/src/e2e/diff_wrap.rs` (new).

## Interfaces
Consumes: `load_diff_wrap`, `save_diff_wrap` (SP-27); panel widths that unfolding never changes (SP-28).

Produces (private to the app):
```rust
pub(crate) struct LineCut { pub shift: f32, pub part: Option<Range<usize>> } // diff_view.rs, Default
pub(crate) fn patch_row(id, patch, row, height, theme, cut: &LineCut) -> AnyElement;
fn wrap_ranges(text: &str, columns: usize) -> Vec<Range<usize>>;           // byte ranges
fn max_shift(longest: usize, advance: f32, cell: f32) -> f32;              // max(0, advance * (longest + 2) - cell)
```

## Tests
- `a_long_line_can_be_read_to_its_end` (R-P3), e2e, first: `src/main.rs` gets a 2,000 character line; unfold it and press Right until the offset stops changing. The offset is above 0 and equals `max_shift`; every panel's width is what it was before unfolding.
- `wrap_cuts_a_line_into_whole_rows` (R-P3): 2,000 `a` at 80 columns gives 25 ranges of 80; `"ab漢字cd"` at 4 gives `0..5` and `5..10`; `""` at 80 gives `0..0`; `"漢"` at 1 gives `0..3`.
- `the_sideways_limit_is_the_longest_line` (R-P3): `max_shift(2000, 7.2, 400.0)` is 14014.4 (within 0.1); `max_shift(10, 7.2, 400.0)` is 0.
- `each_file_keeps_its_own_offset` (R-P3), e2e: two unfolded files with long lines; Right in the first moves it by 8 advances and leaves the second at 0; Home returns it to 0.
- `wrap_shows_the_whole_line_and_is_remembered` (R-P3), e2e: press `diff-wrap`: the file has more rows, its offset is 0, the panel widths are unchanged, `load_diff_wrap` is `true`; press again: `false` and the old row count.

## Steps
- Root cause: `patch_row` cuts the text cell with `overflow_hidden` and `nowrap`, and nothing in the Diff panel scrolls sideways.
- [ ] Write test 1; it fails because no offset exists.
- [ ] Give `patch_row` a `LineCut`: the text is shifted left by `shift` inside the clipped cell (as `split_cell` does); `part` draws that slice, and a part after the first has blank numbers and marker. `diff_view.rs` passes the default.
- [ ] Measure the list's width with a `canvas` and notify when it changes; the cell is that less the two number columns and the marker. The column advance is the mono font's `ch_advance` at the row's size, else `CHAR_W`.
- [ ] Keep one offset per unfolded file. A horizontal wheel or trackpad delta (or Shift with a vertical one) over its rows moves it, clamped to `max_shift`, and does not scroll the list.
- [ ] Make the panel a tab stop with visible focus: Left and Right move the file last unfolded or clicked by 8 columns, Home returns to 0.
- [ ] Add the header button `diff-wrap`: label "Wrap", tooltip "Wrap long lines", selected while on, `HIT_TARGET` high. It saves with `save_diff_wrap` in the background and is loaded when the panel is made.
- [ ] The list keeps one row height: with wrap on, `build_rows` takes `Some(columns)` and emits one `Row::Diff` of `ROW_HEIGHT` per part. `PATCH_CAP` still counts patch lines.
- [ ] Tests 2 to 5 pass; update docs/UI.md.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- The split diff tab: `diff_view.rs` looks and behaves as before.
- Panel widths and dividers (SP-28).

## Stop and report when
Standard.
