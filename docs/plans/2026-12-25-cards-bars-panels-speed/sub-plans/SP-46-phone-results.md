---
id: SP-46
title: "Result cards on the phone: row 56"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-09, SP-42]
base_sha:
status: todo
---
## Goal
A result card is readable on the phone: headline, outcome, lists, numbers, notes, parts, facts and pictures, with the mock-up and the diff named and not sent.

## Read first
Read only these sections.
- `docs/plans/2026-12-25-cards-bars-panels-speed/SPEC.md` R-C2, R-C7, R-C8, R-C10; `docs/plans/2026-12-25-cards-bars-panels-speed/decisions/007-result-card-look.md`, `docs/plans/2026-12-25-cards-bars-panels-speed/decisions/008-pictures.md`, `docs/plans/2026-12-25-cards-bars-panels-speed/decisions/029-result-record-limits.md`; row 56 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings/06d-phone-web.md`.
- `crates/core/src/result_record.rs` (SP-37: types, what `files` and `checks` count, what `Picture::file` holds); `crates/app/src/result_view.rs` (SP-42: `ResultView` and its texts).
Each citation below is where a section starts: read that whole function or block, no more.
- card_json: `crates/app/src/phone/api.rs:L462-463`
> fn card_json(card: &Card, roots: &Roots) -> Value {
>     // The commands a permission card asks about are approved as they are written.
- picture_type, read_picture, picture: `crates/app/src/phone/api.rs:L618-619`
> fn picture_type(bytes: &[u8]) -> Option<&'static str> {
>     if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
- picture and evidence: `crates/app/src/phone/web/app.js:L213-214`
> function picture(card, slot, name) {
>   return h("figure", {},
- cardElement: `crates/app/src/phone/web/app.js:L314-315`
> function cardElement(card) {
>   return h("article", { "aria-label": card.title, "data-busy": busy.has(card.id) },
- Pattern: `card_json` for the JSON, `crates/app/src/phone/web_tests.rs` `markup_is_text` for escaping.

## Files
- Modify: `crates/app/src/phone/api.rs`, `crates/app/src/phone/web/app.js`, `crates/app/src/phone/web/app.css`, `docs/FORMATS.md` (section "Phone server": the result fields, the picture slots, 5 MiB), `docs/UI.md` (result cards on the phone).
- Test: `mod tests` of `api.rs`, `crates/app/src/phone/web_tests.rs`.

## Interfaces
- Consumes, from PLAN.md: `Card.result: Option<ResultRecord>`; `ResultRecord { content, parts, facts, tree }`; `Content`, `Part`, `ResultFacts`, `Measure`, `Picture`, `PartState { Failed, Open, Done }` ("this order is the drawing order"); `pub fn result_view(card: &Card, now: OffsetDateTime) -> ResultView;` with `pub boxes: Vec<BoxKind>, pub quiet_facts: Option<String>`; SP-06's `told` and `Roots::new`; SP-09's `enlarge`.
- `card_json` gains `"mock": "<title>"|null` in `evidence` and `"result": null | {"headline","outcome","boxes":[..],"added","removed","changed","numbers":[{"label","before","after"}],"notes","pictures":[..],"quiet_facts", <each other text field of ResultView, under its field name>,"tree":{"total","finished","failed","ended","stopped"}|null,"parts":[{"ticket","label","state", <content fields as above>}]}`. `outcome`, `state` and `boxes` are lower case.
- A picture is `{"caption","slot"}` or `{"caption","before":"<slot>","after":"<slot>"}`. Slot: `r-<p>-<n>-<one|before|after>`, `p` 0 for the card and i+1 for `parts[i]` as recorded. No path or file name is sent.
- `fn result_picture(folder: &Path, record: &ResultRecord, slot: &str) -> Option<PathBuf>`, `folder` = `view.ws.root()/.kiln/cards`: only a file the record names, two normal path components (`<id>/<n>.png`, where the id can differ from the card's for a Ghost's part), canonical inside `folder`.
- Picture limit for these slots: 5 MiB (decision 029 allows 5 MB a picture; the 4 MiB of `PICTURE_BYTES` would drop valid ones). Magic-byte check as now.

Sent: all texts, through `told`. Named only: the mock-up (its title, "open it on the computer") and the diff ("The diff is on the computer"); agent HTML and code are never served to the page.

## Tests
- `a_result_is_told_without_folders_failed_parts_first` (row 56), `api.rs`: parts recorded `Done`, `Failed`, `Open`: sent states `["failed","open","done"]`; an `added` line `wrote /srv/acme/a.rs` is sent as `wrote a.rs`; `quiet_facts` equals `result_view(&card, now).quiet_facts`.
- `only_pictures_named_by_the_card_are_found` (row 56), `api.rs`: record naming `a.png` in the card's folder: `r-0-0-one` gives that file; `r-0-1-one`, `r-1-0-one`, `image` give `None`; a record naming `../a.png` or `/x/a.png` gives `None`.
- `the_mock_and_diff_are_named_not_sent` (row 56), `api.rs`: a card with mock `{path: /tmp/x/m.html, title: "New bar"}` and `diff` true sends `evidence.mock` `"New bar"`, `evidence.diff` `true`, and no string containing `m.html`.
- `a_result_card_reads_as_text_and_opens_one_part_at_a_time` (row 56), `web_tests.rs`: fake card with a result whose headline and notes hold `MARKUP`, two parts and a mock: no `img` or `b` element from the text; opening part 2 leaves part 1 closed; `Details` shows `The diff is on the computer` and not `true`.
- `an_empty_result_shows_its_last_message_and_facts` (R-C8), `web_tests.rs`: `boxes: []`, `body: "Done."`, `quiet_facts: "3 min"`: the article shows `Done.` outside any `details`, then `3 min`, and no list headings.

## Steps
- [ ] Root cause: the page puts the `diff` flag into a `<pre>`, so it reads `true`, and no `mock` or result is sent. Write the third test first.
- [ ] Add the fields to `card_json`; sort parts stably by the `PartState` declaration order.
- [ ] Add `result_picture` and the slot branch in `picture`.
- [ ] Page: under the title, the outcome as a tag (`Partial`, `Failed`; none for done) and the headline when it differs from the title. Draw boxes in `boxes` order, only those with content: `Added`, `Removed`, `Changed`, numbers as `label: before → after`, notes, pictures (SP-09's enlarge, lazy `loading="lazy"`), cost and checks from the sent texts. `tree` reads `<finished> of <total> parts finished, <failed> failed`. Every text through `h()` children, never `innerHTML`.
- [ ] Each part is a `details` (`data-keep="part-<i>"`), summary `state · ticket or label · headline`; opening one closes the others.
- [ ] Update `docs/FORMATS.md` and `docs/UI.md`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
The record and its checks (SP-37), placing and facts (SP-39, SP-40), the app's panel and wide view (SP-42, SP-43), saved pages (SP-44).

## Stop and report when
Standard.
