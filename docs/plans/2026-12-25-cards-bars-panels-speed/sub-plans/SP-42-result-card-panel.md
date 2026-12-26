---
id: SP-42
title: The result card in the panel
kind: code
repo: kiln
model: sonnet
depends_on: [SP-39, SP-41]
base_sha:
status: done
---
## Goal

A card with a result record is drawn in the 460 px panel as a header, only the boxes it has content for, and its buttons.

## Read first

Read only these sections.
- SPEC.md R-C7 and R-C8; decisions 003, 007, 029, 035; PLAN.md "Interfaces" (SP-37, SP-42).
- The owner's sketch `images/1-session-card-sketch.png` in the plan folder: rounded boxes of different sizes with space between.
- `crates/app/src/cards_panel/card.rs:L188` (read to line 273), the pattern to follow
>         .flex()
- `crates/app/src/cards_panel.rs:L514` (read to line 560)
>     fn view_of(
- `crates/app/src/cards_panel.rs:L644` (read to line 704)
>             CardCmd::Choose { id, key } => {
- `crates/app/src/cards_model.rs:L468` (read to line 524)
> pub struct CardView {
- `crates/app/src/cards_model.rs:L781` (read to line 848)
> pub fn card_view(card: &Card, expanded: bool, now: OffsetDateTime) -> CardView {
- `crates/app/src/tokens.rs:L21` (read to line 47)
>     pub const XS: Pixels = px(4.0);
- `docs/UI.md:L11` (read to line 24)
> ## Motion
- `docs/UI.md:L135` (read to line 147)
> ## Decision cards

## Files

- Create: `crates/app/src/result_view.rs` (pure), `crates/app/src/cards_panel/result.rs`.
- Modify: `crates/app/src/cards_model.rs`, `crates/app/src/cards_panel.rs`, `crates/app/src/cards_panel/card.rs`, `crates/app/src/cards_panel/copy.rs`, `crates/app/src/main.rs`, `crates/core/src/result_record.rs` (`picture_path`), `docs/UI.md`.
- Test: `result_view.rs`, `cards_model.rs`, `crates/app/src/e2e/cards.rs`.

## Interfaces

Consumes: `Card.result: Option<ResultRecord>` and the `result_record` types of SP-37; `usage::format_cost`, `result::format_duration`; `TerminalArea::open_ticket`.

Produces:
```rust
pub enum BoxKind { Pictures, Changed, Numbers, Notes, Parts, Cost, Checks }
pub struct ResultView { pub boxes: Vec<BoxKind>, pub quiet_facts: Option<String>, pub ticket: Option<String>,
  pub headline: String, pub outcome: Option<&'static str>, pub message: Option<String>,
  pub changed: Vec<(char, String)>, pub numbers: Vec<(String, String)>, pub notes: Vec<String>,
  pub pictures: Vec<Picture>, pub parts: Vec<PartRow>, pub tree: Option<String>,
  pub cost_lines: Vec<(String, String)>, pub check_lines: Vec<(String, String)> }
pub struct PartRow { pub name: String, pub state: PartState, pub content: Content, pub facts: Option<String> }
pub fn result_view(card: &Card, now: OffsetDateTime) -> ResultView;
// core result_record.rs (use SP-37's if it has one)
pub fn picture_path(workspace: &Path, file: &str) -> Option<PathBuf>;   // <ws>/.kiln/cards/<file>; None for anything but "<card>/<name>"
// cards_model.rs
CardView.result: Option<ResultView>;
PanelState.parts_open: HashMap<String, usize>;
pub fn toggle_part(&mut self, card: &str, index: usize);
// cards_panel: CardCmd::TogglePart { id, index }, CardCmd::OpenTicket(String)
pub(super) fn boxed(label: &str, theme: &Theme) -> Div;
pub(super) fn ticket_link<V: 'static>(card: &str, ticket: &str, theme: &Theme, cx: &mut Context<V>, on: CardHandler<V>) -> AnyElement;
```

Rules:
- Boxes, in enum order, each only with content. Changed: any of added, removed, changed. Parts: parts or a tree.
- Cost box only when the card has a cost and two or more parts have one: a line per part, then "Total". Checks box only when the card or a part has a failed check: a line per part with checks, then the total. `checks` is read as (passed, failed).
- `quiet_facts` joins what is known with " · ": cost, time, diff, checks, leaving out what its box shows. A missing figure is left out; no cost on a `shared` card reads "cost shared". Diff: "3 files +40 -5", or "no code changes" for 0 files. Checks: "4 checks passed", "1 check passed", "4 of 5 checks passed".
- `message` is `body_md`, only when headline-less content is all empty (no changed, numbers, notes, pictures, parts). `headline` is the record's, else the card title.
- `outcome`: "Partial" or "Failed"; `done` shows nothing. `tree`: "5 of 12", plus " · 1 failed" when failed > 0, " · stopped" when stopped.
- Parts sort by `PartState`, stable.

Look:
- Header: "Result" tag, Ticket link, outcome word with a warning triangle, spacer, Copy, age; the headline below in `text::TITLE` semibold.
- Box: 1 px `theme.border`, `radius::LG`, `space::MD` padding, `space::SM` between boxes, label in `text::CAPTION` muted semibold ("Pictures", "Changed", "Numbers", "Notes", "Parts", "Cost", "Checks").
- Agent text is `text::BODY` foreground, plain and selectable. Kiln's facts (quiet line, Cost, Checks, tree count) are `text::CAPTION` muted.
- Changed lines: a fixed mark column `+` (success), `-` (danger), `~` (muted); screen-reader names "Added", "Removed", "Changed".
- Numbers: label, then "before → after" in `text::TITLE`; without a before, only the after.
- Pictures: `MarkdownImage` at the box's width; a pair side by side under "Before" and "After", the caption below. A picture that does not load shows its file name.
- Parts: a row each (state icon and word, name, headline), a 28 px button; unfolding reveals its content and facts with `wipe_in`, one per card.
- Buttons: **Got it** (primary, the `dismiss` option), **Open diff** (files > 0), **Attach to Working Doc** (when the card has `attach`), then the existing Show Session. A resolved card keeps today's footer.

## Tests

- `pictures_only_is_one_box` (R-C8): one picture, no facts → boxes `[Pictures]`, `quiet_facts` `None`, `message` `None`.
- `an_empty_result_is_the_last_message_and_one_facts_line` (R-C8): body "Done.", cost 1_240_000, secs 303, files (3,40,5), checks (4,0) → boxes `[]`, message "Done.", quiet "~$1.24 · 5m 03s · 3 files +40 -5 · 4 checks passed".
- `everything_is_seven_boxes` (R-C8): all content, two parts with costs, checks (4,1) → the seven in enum order, quiet "5m 03s · 3 files +40 -5".
- `a_missing_figure_is_left_out` (R-C8): cost `None`, secs 42, files (0,0,0), checks `None` → "42s · no code changes".
- `parts_come_failed_then_open_then_done` (R-C7): a Done, b Open, c Failed, d Done → names `[c, b, a, d]`.
- `a_tree_says_how_far_it_is` (R-C7): total 12, finished 5, failed 1 → "5 of 12 · 1 failed".
- `one_part_is_unfolded_at_a_time` (R-C7), `cards_model.rs`: toggle 0 → `Some(0)`; toggle 1 → `Some(1)`; toggle 1 → none.
- `enter_on_a_result_card_says_got_it` (R-C8), e2e: focus it, press Enter → stored option `dismiss`.

## Steps
- [ ] Write `result_view.rs` and its tests; the first six pass.
- [ ] Add `picture_path`, `CardView.result` and `toggle_part`; the seventh passes.
- [ ] Draw `result.rs`; `render_card` uses it when `v.result` is some, instead of body, facts line and rows. Cards without a record draw as today.
- [ ] Wire the two new commands, add the box texts to `card_text` for Copy, add the e2e test.
- [ ] Describe the result card under "Decision cards" in docs/UI.md.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Wide view and picture presses (SP-43), Save as page (SP-44), decision cards (SP-45), the phone (SP-46), raising and joining cards (SP-39, SP-40).

## Stop and report when
Standard.
