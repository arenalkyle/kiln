---
id: SP-37
title: Result record, checks and pictures
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: todo
---
## Goal

Core can check a result draft, copy its pictures into the Workspace, and store the record on a card in `cards.jsonl`.

## Read first

Read only these.

- SPEC R-C1, R-C10; decisions 002, 029; `docs/adr/` 0027.
- PLAN.md "Interfaces", the SP-37 block.
- Pattern: `crates/core/src/decide.rs:L85-193` (all broken rules in one list, picture checks).
> fn line(name: &str, text: &str, broken: &mut Vec<String>) -> String {
- `crates/core/src/cards.rs:L234-281`.
> #[derive(Debug, Clone, PartialEq)]
- `crates/core/src/cards.rs:L319-375`.
> fn to_json(&self) -> Value {
- `crates/core/src/cards.rs:L433-481`.
> fn line(ty: &str, ts: OffsetDateTime, fields: Value) -> String {
- `crates/core/src/cards.rs:L540-640`.
> fn apply_line(&mut self, line: &str) -> bool {
- `docs/FORMATS.md:L596-631`.
> Local app data, never part of a Workspace: `<local app data>/cards.jsonl` (`KILN_DATA_DIR` overrides the data folder), shared by all Workspaces (each card names its own). Append-only JSON lines, UTF-8, `\n`-terminated; every record has `"v":1`, `"ts"` (RFC 3339 UTC, milliseconds) and `"type"`. Readers skip and count lines that are not valid records or carry another `v`, ignore an unfinished last line, and ignore a resolution of an unknown card; the first resolution of a card wins.

## Files

- Create: `crates/core/src/result_record.rs`
- Modify: `crates/core/src/cards.rs`, `crates/core/src/decide.rs`, `crates/core/src/lib.rs`, `docs/FORMATS.md`
- Test: unit tests in `crates/core/src/result_record.rs` and `crates/core/src/cards.rs`

## Interfaces

Consumes from `decide.rs`, shared by making them `pub(crate)` where they are, not moved and not copied: `line`, `max_chars`, `plain`, `inside`, `check_image`. `MAX_IMAGE_BYTES` is already public.

Produces: every type and function of the PLAN.md SP-37 block, exactly. `ResultDraft`, `PictureDraft` and `PartDraft` fields are `pub(crate)`. `ResultFacts` derives `Default`. `CheckedResult` is opaque: the cleaned draft plus the canonical source path of every picture. Also:

```rust
pub const MAX_PICTURE_FILES: usize = 12;
pub const MAX_PICTURE_BYTES: u64 = 20 * 1024 * 1024;
pub fn plain_text(content: &Content, parts: &[Part]) -> String;   // body_md of a result card
pub(crate) fn prune_pictures(ws: &Workspace, card: &str, record: &ResultRecord);
impl CardStore { pub fn append_result(&self, card: &Card) -> Result<()>; }
```

Draft JSON. Only `headline` is required. A picture has `path`, or both `before` and `after`. A part takes `ticket` and/or `label` (at least one) and the draft's other keys, not `parts`.

```json
{"headline":"Result cards join per Ticket","outcome":"done","ticket":"kiln-7",
 "added":["kiln result"],"removed":["Catch up"],"changed":["Cards show facts"],
 "numbers":[{"label":"Cold start","before":"900 ms","after":"420 ms"}],
 "notes":["Restart the app once"],
 "pictures":[{"path":"shots/new.png","caption":"Card"},{"before":"a.png","after":"b.png","caption":"Bar"}],
 "parts":[{"ticket":"kiln-7.1","headline":"Record stored","outcome":"partial"}]}
```

Stored record (the `result` key of a card). Empty lists, `None` values and an absent `tree` are left out; `shared` is written only when true. `file`, `before` and `after` are relative to `<Workspace>/.kiln/cards/`.

```json
{"content":{"headline":"Result cards join per Ticket","outcome":"done","added":["kiln result"],
   "numbers":[{"label":"Cold start","before":"900 ms","after":"420 ms"}],
   "pictures":[{"file":"01a2/1.png","caption":"Card"},{"before":"01a2/2.png","after":"01a2/3.png","caption":"Bar"}]},
 "parts":[{"ticket":"kiln-7.1","state":"open","content":{"headline":"Record stored","outcome":"partial"},"facts":{}}],
 "facts":{"tickets":["kiln-7"],"sessions":["01a297f1437c943970f2"],"cost_micros":3000000,"prices":"2026-12-24",
   "tokens":1100000,"secs":720,"files":[3,40,5],"checks":[2,1]},
 "tree":{"total":12,"finished":5,"failed":0,"ended":false,"stopped":false}}
```

New line in `cards.jsonl`; `v` stays 1:

```json
{"v":1,"ts":"2026-12-25T10:00:00.000Z","type":"card_result","id":"01a2","title":"...","body_md":"...","ticket":"kiln-7","meta":{},"result":{}}
```

It replaces `title`, `body_md`, `ticket`, `meta` and `result` of an open card; on a resolved or unknown card it changes nothing. `ticket` may be null.

## Tests

In `crates/core/src/result_record.rs`:

- `every_broken_rule_is_reported_at_once` (R-C1): an 81-character headline, 9 `added` items and `ticket` `zz-9` that `known` rejects give exactly `["headline has 81 characters, at most 80", "added has 9 items, at most 8", "ticket \"zz-9\" is not a Ticket in this Workspace"]`.
- `an_unknown_key_is_refused` (R-C1): `{"headline":"a","color":"red"}` fails to deserialize and the message contains `color`.
- `only_a_headline_is_required` (R-C1): `{"headline":"a"}` checks; outcome is `Done`, every list empty.
- `pictures_are_copied_and_numbered` (R-C10): one PNG and one pair give `<card>/1.png`, `<card>/2.png`, `<card>/3.png`; a second call for the same card gives `<card>/4.png` for one picture.
- `too_many_or_outside_pictures_are_refused` (R-C10): 13 files give `pictures are 13 files, at most 12`; a file outside `roots` gives `picture "<path>" is outside the Session's repository and the Workspace`.
- `a_failed_copy_leaves_nothing` (R-C10): delete the second source after `check`; `copy_pictures` errs and `<Workspace>/.kiln/cards/<card>` does not exist.

In `crates/core/src/cards.rs`:

- `a_result_line_updates_only_an_open_card` (R-C1): create, `append_result` with headline `b`: loaded title is `b` and `result` is equal. Resolve, `append_result` with `c`: title stays `b`, `skipped` is 0.

## Steps

- [ ] Add the types. `Outcome` and `PartState` serialize lowercase; `Picture` is `serde(untagged)`; draft types use `deny_unknown_fields`. `cargo build -p kiln-core` passes.
- [ ] `check`: clean every string with `line`, then limits: headline 80; `added`, `removed`, `changed` 8 items of 120; numbers 3, label 24, before/after 16; notes 5 of 200; parts 20, part label 80; captions 80 (may be empty). Indexed names (`added[2]`, `parts[0].headline`). Other messages: `parts[0] needs a ticket or a label`, `picture needs path, or before and after`, `pictures are N bytes, at most 20971520 (20 MB)`. Files and bytes count across the draft and its parts; each file passes `inside` and `check_image`. An unknown key or a JSON type error is a parse error and is reported alone, as `kiln decide` does.
- [ ] `copy_pictures`: copy into a staging folder under `.kiln/cards/`, then move into `<card>/` as `<n>.png` or `<n>.jpg` (by content, as `check_image` reads it), `n` following the highest there. Never overwrite. On any error remove staged and moved files and a folder it created. `prune_pictures` removes files of the card folder the record no longer names.
- [ ] `cards.rs`: `Card.result: Option<ResultRecord>`, written as `result` only when some, `append_result`, and `card_result` in `apply_line`. `plain_text`: the headline, then each non-empty list under `Added`, `Removed`, `Changed`, `Numbers`, `Notes`, `Parts` as `- ` lines.
- [ ] FORMATS.md: the record, the line, the picture folder, and that an older Kiln skips the line and shows title and `body_md`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

The command (SP-38), placing and facts (SP-39), tree state (SP-40), Passed (SP-41), drawing (SP-42).

## Stop and report when
Standard.
