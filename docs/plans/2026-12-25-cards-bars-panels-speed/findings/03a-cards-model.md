# Findings 03a: card model, raisers, Decision cards, CLI

## Card kinds and labels

- The stored kind is `CardKind`, which has two values, Decision and Info. **Evidence:** `crates/core/src/cards.rs:L23-25`
> pub enum CardKind {
>     Decision,
>     Info,

- The tag `Label` has seven values: decision, pr, finding, script, skill, hook and result. Improvement cards are Decision cards with the skill, hook or script label. **Evidence:** `crates/core/src/cards.rs:L47-49`
> pub enum Label {
>     Decision,
>     Pr,

- `FileRef` holds a path and an optional line. **Evidence:** `crates/core/src/cards.rs:L160-162`
> pub struct FileRef {
>     pub path: String,
>     pub line: Option<u32>,

- Cards are stored in `<local app data>/cards.jsonl`, outside the Workspace. **Evidence:** `docs/FORMATS.md:L598`
> Local app data, never part of a Workspace: `<local app data>/cards.jsonl`

## Raisers

- `kiln decide` raises agent Decision cards through `raise`. **Evidence:** `crates/core/src/decide.rs:L388`
> pub fn raise(

- PR cards are raised by `pr_card.rs`. **Evidence:** `crates/core/src/pr_card.rs:L196`
> pub fn raise(

- Retro cards are raised by `retro/raise.rs`. **Evidence:** `crates/core/src/retro/raise.rs:L80`
> pub fn raise(

- Script cards are raised by `scripts/card.rs`. **Evidence:** `crates/core/src/scripts/card.rs:L368`
> pub fn raise(

- Ghost merge PR cards are raised by `raise_pr_card`. **Evidence:** `crates/core/src/ghost/merge.rs:L270`
> pub(super) fn raise_pr_card(&mut self, ticket: &str, why: &str) -> Result<()> {

## Decision cards

- `kiln decide --replaces` marks the old card replaced when it raises a new one. **Evidence:** `crates/core/src/decide.rs:L466`
> store.append_resolved(&old.id, REPLACED, OffsetDateTime::now_utc())?;

- A delivery to an Ended Session is blocked and is not sent. **Evidence:** `crates/core/src/review/deliver.rs:L666`
> if s.state == SessionState::Ended {

- The CLI card group has List, Show, Deliveries, CancelDelivery, Resolve and PutAside. **Evidence:** `crates/cli/src/cards.rs:L19`
> pub enum CardsCmd {

## Unverified

Do open Decision cards close when their Session ends or their Ticket closes? A search of the card code for withdraw, expire or close found nothing, but the answer is not yet settled.

Is there a CLI command to withdraw a card? None is listed in `CardsCmd`; the search for one is not complete.

The architecture map (`docs/ARCHITECTURE.md`) names `cards` and `scripts` but not the result card or the Ghost merge raiser; this is a navigation gap, not checked further.
