---
id: SP-38
title: kiln result, Primer and Ghost skill
kind: code
repo: kiln
model: sonnet
depends_on: [SP-33, SP-37]
base_sha:
status: done
---
## Goal

An agent inside a Session hands in its result with `kiln result`, and the Primer and the Ghost skill tell it to.

## Read first

Read only these.

- SPEC R-C1; decisions 002, 029; PLAN.md "Interfaces", SP-38 block; SP-37 "Interfaces".
- Pattern: `crates/cli/src/decide.rs`, the whole file.
- `crates/core/src/decide.rs:L355-403`.
> fn roots(session: &SessionRecord) -> Result<Vec<PathBuf>> {
- `crates/core/src/result.rs:L279-327`.
> pub fn result_card(s: &SessionRecord, result: Option<&ResultText>, facts: &str) -> Card {
- `crates/cli/src/main.rs:L95-101`.
> #[command(subcommand)]
- `crates/cli/src/main.rs:L245-252`.
> cards::run(session, &dirs, command)?;
- `crates/core/src/primer.rs:L195-278`, also `crates/core/kit/skills/ghost/SKILL.md`.
> const ASKING: &str = r#"
- `docs/CLI.md:L363-366`.
> ## Result cards

## Files

- Create: `crates/cli/src/result.rs`
- Modify: `crates/core/src/result.rs`, `crates/core/src/decide.rs`, `crates/cli/src/main.rs`, `crates/core/src/primer.rs`, `crates/core/kit/skills/ghost/SKILL.md`, `docs/CLI.md`
- Test: Create `crates/cli/tests/result.rs`; unit test in `crates/core/src/primer.rs`

## Interfaces

Consumes: `check`, `copy_pictures`, `prune_pictures`, `plain_text`, `CardStore::append_result` (SP-37); `decide::lock`, and `decide::roots` made `pub(crate)`.

Produces:

```rust
// core/src/result.rs
pub fn hand_in(store: &CardStore, ws: &Workspace, index: &Index, session: &SessionRecord, draft: &ResultDraft, base: &Path, write: bool) -> Result<HandIn>;
pub enum HandIn { Refused(Vec<String>), Valid, Written(Vec<Card>) }
```

Command: `kiln result --file <FILE|-> [--check] [--json]`, run like `kiln decide`: it needs `KILN_SESSION`, else it fails with `KILN_SESSION is not set: \`kiln result\` only works inside a Session started by Kiln`. Relative picture paths start at the current folder.

Output: `--check` prints `the result is valid` (`--json`: `{"valid":true}`). A hand-in prints `handed in: card <id>` per card (`--json`: `{"cards":[<card>]}`, the shape of `cards show --json`). A refusal prints `error: the result was not handed in:` and one `- rule` line each on stderr, exit code 2, nothing written.

The result card: kind Info; title and `result.content.headline` are the headline; `body_md` is `plain_text(&content, &parts)`; `ticket` is the draft's `ticket`, else the Session's, resolved to its canonical ID (External IDs stay); `session` and `workspace` from the Session; options `attach` (not for Scratch) then `dismiss` labelled `Got it`; meta `{"type":"session_result","binding":...,"handed":true,"has_text":true}`; `result.facts` holds only `tickets` and `sessions`; parts get state `Failed` for `failed`, `Open` for `partial`, `Done` for `done`.

Primer, a new constant placed first in `comments` in `build_with`, so it counts towards `PRIMER_CAP`:

```text
- Hand in what you did before you end: `kiln result --file -` with JSON {"headline", "added", "removed", "changed", "notes"}; only "headline" is required (`kiln result --help`).
```

Ghost skill, a new item in "Output only", before the JSON item:

```text
- one `kiln result --file -` just before the final JSON, not in a review step (`kiln result --help`; skip it if `kiln` does not have it);
```

## Tests

In `crates/cli/tests/result.rs`, set up like `crates/cli/tests/decide.rs`:

- `a_full_result_makes_one_card` (R-C1): headline `Done it`, one `added`, one note, one PNG: exit 0; one card with title `Done it`, label `result`, one file `<Workspace>/.kiln/cards/<id>/1.png`.
- `a_partial_result_keeps_its_outcome` (R-C1): `{"headline":"Half","outcome":"partial"}`: exit 0, `result.content.outcome` is `partial`.
- `an_invalid_result_is_refused_with_every_rule` (R-C1): no headline and 6 notes: exit 2, stderr has `- headline is missing` and `- notes has 6 items, at most 5`; no card.
- `check_writes_nothing` (R-C1): `--check --json` on a valid draft with a picture: stdout `{"valid":true}`, no card, no `.kiln/cards` folder.
- `a_second_hand_in_replaces_the_first` (R-C1): hand in `one` with a picture, then `two` without: one card, title `two`, its picture folder holds no file.
- `outside_a_session_it_is_refused` (R-C1): without `KILN_SESSION`: exit code not 0, stderr contains `KILN_SESSION is not set`.

In `crates/core/src/primer.rs`:

- `every_primer_says_to_hand_in_a_result` (R-C1): a Scratch and a Ticket Primer contain ``kiln result --file -`` and are at most 3072 bytes.

## Steps

- [ ] `hand_in`: run `check` with `roots(session)` and `known` = the index resolves the ID, or it equals the Session's binding ID. Refused: return it. `write` false: `Valid`.
- [ ] Under `decide::lock`: take the open card with meta `handed` whose `result.facts.sessions` holds this Session, else `Card::new`; `copy_pictures` for its ID; set the fields; `append_created` or `append_result`; then `prune_pictures`. A failed copy returns the error and writes no line.
- [ ] CLI: `ResultArgs` with a `long_about` giving the draft example and every limit of SP-37; reuse or copy `decode` and `read_input` of `decide.rs`; check without write first, then write, after the same index sync `decide` does. Add `Result` to `Command` and the exit code to the doc comment in `crates/cli/src/main.rs`.
- [ ] Add the Primer constant and the skill item, wording exactly as above.
- [ ] CLI.md: a `kiln result` part in "Result cards" with flags, draft keys, limits, output and exit codes.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Cards per Ticket home, joining other Sessions' cards, facts, automatic cards (SP-39); holding a Ghost's result back (SP-40); drawing (SP-42).

## Stop and report when
Standard.
