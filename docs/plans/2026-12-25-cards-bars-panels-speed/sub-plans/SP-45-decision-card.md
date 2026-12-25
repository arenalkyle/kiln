---
id: SP-45
title: Decision cards in the new look
kind: code
repo: kiln
model: sonnet
depends_on: [SP-44]
base_sha:
status: todo
---
## Goal

A Decision card gets the result card's header, boxes and wide view, with a pick list that marks the default, and delivers the same answer as today.

## Read first

Read only these sections.
- `docs/UI.md:L135` (read to line 147)
> ## Decision cards
- `crates/app/src/cards_panel/card.rs:L144` (read to line 154)
>         .on_action(cx.listener({
- `crates/app/src/cards_panel/card.rs:L204` (read to line 280)
>     let muted = theme.muted_foreground;
- `crates/app/src/cards_panel/card.rs:L311` (read to line 355)
>     if !v.rows.is_empty() {
- `crates/app/src/cards_panel/card.rs:L407` (read to line 480)
> /// An option as a row: a radio mark, the label and the "Recommended" tag, then what it gives up
- `crates/app/src/cards_panel/answer.rs:L47` (read to line 122)
>     if compared {
- `crates/app/src/cards_panel/answer.rs:L234` (read to line 242)
>     if compared && v.agent {
- `crates/app/src/cards_panel.rs:L116` (read to line 132)
> pub fn bind_keys(cx: &mut App) {
- `crates/app/src/cards_panel.rs:L888` (read to line 918)
>     /// What `cmd` would send: the card, the option key and the text. `None` when nothing.
- `crates/app/src/cards_panel.rs:L973` (read to line 985)
>     ) -> Option<Entity<InputState>> {
- `crates/app/src/cards_model.rs:L304` (read to line 319)
> /// What sending a card does, as the option key and the text that goes with it. `agent` cards
- `crates/app/src/cards_panel/result.rs` (SP-42), the pattern: `boxed`, `ticket_link`, the header.

## Files

- Create: none.
- Modify: `crates/app/src/cards_model.rs`, `crates/app/src/cards_panel.rs`, `crates/app/src/cards_panel/card.rs`, `crates/app/src/cards_panel/answer.rs`, `crates/app/src/cards_panel/pr.rs` and `crates/app/src/cards_panel/proposal.rs` (only if the frame needs it), `docs/UI.md`.
- Test: `cards_model.rs`, `crates/app/src/e2e/cards.rs`.

## Interfaces

Consumes: `boxed`, `ticket_link` (SP-42); `wide_view::{columns, Look}` (SP-43); `TerminalArea::answer_card_option`, unchanged.

Produces:
```rust
// cards_model.rs
pub fn stepped(rows: &[OptionRow], current: Option<&str>, by: i32) -> Option<String>;  // clamped, no wrap; None -> the recommended row, else the first
pub enum How { Send, FromBox, Other, Decline }
pub fn answer_for(agent: bool, how: How, chosen: Option<&str>, text: &str) -> Option<(String, Option<String>)>;
```
`answer_for` holds the match now in `answer_of`, unchanged, on `outgoing`. `view_of` and `answer_of` take the same stored choice, so what is shown is what is sent. Nothing is chosen at first, as docs/UI.md says: a stray Enter must not answer a card.

Look:
- Header for every card: label tag, Ticket link, the existing Session button, "In conversation" and "Urgent", spacer, Copy, age; the title below. `who` no longer repeats the Ticket.
- Decision boxes: **Answer** (the one-sentence answer and short body, when present), **Options** (rows, field, effect, buttons), **Evidence** (the existing fold, when present). Wide, by `columns` with Answer and Evidence leading: three boxes give two columns, else one.
- A row is a radio mark, its number (1 to 3), the label and, on the recommended one, a tag "default". Only the chosen row shows "Gives up …", "Gets …" and what it does, revealed with `wipe_in`; the separate effect line goes. With nothing chosen: "Nothing is chosen yet."
- Screen reader: each row is a radio with its label, "default" and whether it is chosen.
- Keys on the focused card: Up and Down move the choice when the card has rows (other cards keep `CardScroll`; page keys unchanged). `1` to `3`, Enter, `L`, `w`, Esc and Ctrl+Enter (Cmd+Enter) stay.
- Field placeholder "Anything to add?" (agent cards only, as today).
- Buttons show their key in muted caption: primary "Enter", Later "L"; the field shows the send key. Something else and Decline have none.
- Pull request, script and proposal cards: the new header and frame only; their bodies, buttons and keys do not change.
- Enter and Ctrl+Enter behave as today, so no existing assertion changes.

## Tests

- `the_default_is_marked_and_not_chosen` (R-C12), `cards_model.rs`: rows 1, 2 (recommended), nothing stored: row 2 has the tag "default", no row is chosen.
- `arrows_move_the_choice_and_stop_at_the_ends` (R-C12): keys 1, 2, 3: from "2" by 1 → "3"; from "3" by 1 → "3"; from "1" by -1 → "1"; from `None` by 1 → the recommended row, "2" when 2 is recommended, "1" when none is.
- `the_other_answers_are_as_before` (R-C12): agent `Other`, " rather not " → ("other", "rather not"); `Decline`, "" → ("decline", `None`); `Send`, chosen "2", "" → ("2", `None`); `Decline` not agent → `None`.
- `enter_alone_sends_nothing` (R-C12), e2e: focus an agent card, Enter → the card is still open; the existing `a_card_is_answered_and_put_aside_with_the_keyboard` passes unchanged.
- `an_option_goes_with_its_note` (R-C12), e2e: press `2`, type "with a test", send key → option "2", text "with a test".
- `later_puts_the_card_aside` (R-C12), e2e: `l` → `put_aside` true, card still open.
- `down_starts_at_the_default` (R-C12), e2e: option 1 recommended: Down, Enter → option "1"; on a fresh card Down, Down, Enter → option "2".

## Steps
- [ ] Add `effective_choice`, `stepped`, `How` and `answer_for`; their three tests pass.
- [ ] Use them in `view_of`, `answer_of` and the arrow handler.
- [ ] Draw the header, boxes and pick list; then the field, button shortcuts and wide columns.
- [ ] Give the other card kinds the frame; their existing tests pass unchanged.
- [ ] Add the four e2e tests, update the old assertion, and rewrite the Decision card text in docs/UI.md.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Passed cards (SP-41), result cards (SP-42 to SP-44), the phone page (SP-46), `kiln decide` and delivery.

## Stop and report when
Standard.
