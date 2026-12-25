# Findings 03b: result cards, pictures, mock-ups, Catch-up

## Result cards

- `result::raise` raises result cards for Sessions that ended in its window. **Evidence:** `crates/core/src/result.rs:L346`
> pub fn raise(index: &Index, dirs: &Dirs, now: OffsetDateTime) -> Result<Vec<Card>> {

- Each result card is written once per Session. **Evidence:** `crates/core/src/result.rs:L367`
> let card = result_card(&s, result.as_ref(), &facts_for(index, &s));

- Ticket Sessions opt in through `TicketPrefs::result_cards`. **Evidence:** `crates/core/src/result.rs:L337`
> Some(id) => prefs.result_cards(index.workspace(), id),

- A result card is built from the agent's last message and a facts line. **Evidence:** `crates/core/src/result.rs:L279`
> pub fn result_card(s: &SessionRecord, result: Option<&ResultText>, facts: &str) -> Card {

- The facts line is built from the index by `facts_line`. **Evidence:** `crates/core/src/result.rs:L208`
> pub fn facts_line(

- Sub-agents never get cards. **Evidence:** `crates/core/src/result.rs:L2-3`
> //! status). Sub-agents never get cards. Attaching the result to the Working Doc lives in

## Pictures and mock-ups

- PR cards draw pictures through `card_image`. **Evidence:** `crates/app/src/cards_panel/pr.rs:L79`
> .child(match card_image(path) {

- The evidence block draws one image per entry. **Evidence:** `crates/app/src/cards_panel/evidence.rs:L105`
> out = out.child(match card_image(image) {

- A card can open an HTML file through its Mock field. **Evidence:** `crates/app/src/cards_panel.rs:L611`
> if let Err(e) = crate::webview::open_mock(&path) {

- Mock-ups are planned as phase 54.2. **Evidence:** `docs/phases/54-improvement-cards.md:L45`
> ## 54.2 In the app, and HTML mock-ups (builder)

## Catch-up

- The Catch-up summary uses the custom `summary_command` when it is set. **Evidence:** `crates/core/src/catchup/summary.rs:L44`
> let custom = settings.summary_command.as_deref().map(str::trim);

- Catch-up state is `catchup.json`, which records when each Workspace's brief was last viewed. **Evidence:** `docs/FORMATS.md:L831`
> Local app data: `<local app data>/catchup.json`. Records when each Workspace's Catch-up brief was last viewed;

## Unverified

Can a picture be enlarged or zoomed in a card? Not found in the card code by search.

Do Ghost sessions get result cards? Not verified; the Binding of a Ghost session was not traced.

Does the phone page show Catch-up? A search of the phone sources found no reference; not checked further.
