---
id: SP-44
title: Save as page, page per tree
kind: code
repo: kiln
model: sonnet
depends_on: [SP-18, SP-40, SP-43]
base_sha:
status: done
---
## Goal

Any result card saves as one self-contained HTML file, and with the setting on every finished Ghost tree gets one page in the Workspace.

## Read first

Read only these sections.
- SPEC.md R-C11; decisions 009, 029; `docs/adr/0027-result-cards.md`; PLAN.md "Interfaces" (SP-37, SP-44).
- `crates/core/src/result.rs:L342` (read to line 373), the pattern (load, filter, write once)
> /// Raises the result card of every Session of this Workspace that ended within
- `crates/core/src/decide.rs:L365` (read to line 375)
> /// Held while reading and writing, so agents deciding at once keep to the limits.
- `crates/core/src/settings.rs:L779` (read to line 785)
> pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
- `crates/app/src/terminal_area/poll.rs:L224` (read to line 256)
>         let key = workspace_key_of(&self.ws);
- `crates/app/src/settings_view/sections/ghosts.rs:L24` (read to line 56)
> pub(in crate::settings_view) const SECTION: Section = Section {
- `crates/app/src/settings_view/sections/ghosts.rs:L197` (read to line 215)
> fn save_switch(view: &SettingsView, s: &mut Settings, errors: &mut Errors, cx: &App) {
- `docs/FORMATS.md:L75` (read to line 91)
> ## Workspace layout

## Files

- Create: `crates/core/src/result_page.rs`.
- Modify: `crates/core/src/lib.rs`, `crates/app/src/cards_panel/result.rs`, `crates/app/src/cards_panel.rs`, `crates/app/src/terminal_area/poll.rs`, `crates/app/src/settings_view/sections/ghosts.rs`, `docs/FORMATS.md`, `docs/UI.md`.
- Test: `result_page.rs`.

## Interfaces

Consumes: `Card.result`, `TreeState { ended, stopped, .. }`, `Settings::tree_pages`, `result_record::picture_path` (workspace from `card.workspace`), `CardStore::append_updated`, `decide::lock`, `session::workspace_key_of`. `base64` 0.22 is already a dependency of `core`; add none.

Produces:
```rust
pub fn html(card: &Card, ws: &Workspace) -> String;
pub fn page_name(card: &Card) -> String;                       // "<ticket>-<card id>.html"
pub fn save_page(card: &Card, ws: &Workspace, path: &Path) -> Result<()>;
pub fn tree_pages(store: &CardStore, ws: &Workspace, on: bool) -> Result<Vec<PathBuf>>;
// cards_panel: CardCmd::SavePage(String)
```

Rules:
- The page: doctype, UTF-8, viewport, a `Content-Security-Policy` meta `default-src 'none'; img-src data:; style-src 'unsafe-inline'`, inline CSS with `@media (prefers-color-scheme: dark)`, no script and no outside link. Title and headline, Ticket, outcome, then the sections in the card's order with all parts unfolded, then every known fact.
- Every string from the card, names and captions included, escapes `& < > " '`.
- Pictures are `data:image/png` or `data:image/jpeg` URIs chosen by the file's first bytes, a pair side by side under "Before" and "After". A file that cannot be read gives "Picture missing: <name>".
- A card with an empty result shows its message, escaped and pre-wrapped.
- `page_name`: the Ticket ID with every character outside `A-Za-z0-9._-` replaced by `-`; "result" without a Ticket.
- `tree_pages`: nothing when `on` is false. Else, under `decide::lock`, for each open result card of this Workspace whose tree is `ended` or `stopped` and whose `meta["page"]` is unset: write `<Workspace>/.kiln/pages/<page_name>` atomically unless the file exists, then set `meta["page"] = true` with `append_updated`. The mark makes it once over restarts, and a deleted page stays deleted. A failed write leaves the card unmarked for the next poll.
- The poll calls it off the UI thread before it reads the cards; an error goes to stderr as other poll errors do.
- **Save as page**: a ghost button on every result card, open or resolved, after Attach. It opens `cx.prompt_for_new_path` in the Workspace root with `page_name`, writes in the background, pulses the card, and on failure says "Could not save the page: <why>" through the area's notice. A cancelled dialog does nothing. While it runs a second press is ignored.
- Settings, Ghosts page: a switch "Page per finished tree", "Writes an HTML page into the Workspace when a Ghost tree finishes.", off by default, key `tree_pages`. SP-18 made the key; if its row is elsewhere, move it here.

## Tests

- `agent_text_is_escaped` (R-C11): headline `<script>alert(1)</script>` → contains `&lt;script&gt;alert(1)&lt;/script&gt;` and no `<script`.
- `a_picture_is_embedded` (R-C11): a file with the 8 PNG signature bytes → contains `data:image/png;base64,iVBORw0KGgo=`.
- `a_missing_picture_is_named` (R-C11): picture `gone.png` absent → contains "Picture missing: gone.png".
- `the_page_reads_in_light_and_dark` (R-C11): contains `@media (prefers-color-scheme: dark)` and no `http://` or `https://` for a card without URLs.
- `the_file_name_is_safe` (R-C11): Ticket `acme/app#12`, id `abc` → "acme-app-12-abc.html"; no Ticket → "result-abc.html".
- `a_finished_tree_gets_one_page` (R-C11): `on` true → 1 path; again → 0; delete the file, again → 0.
- `the_setting_off_writes_no_page` (R-C11): `on` false → 0 paths and no `.kiln/pages`.
- `only_a_finished_tree_gets_a_page` (R-C11): a running tree and a card without a tree → 0.

## Steps
- [ ] Write `html` and `page_name` with their tests; the first five pass.
- [ ] Write `save_page` and `tree_pages`; the last three pass.
- [ ] Add the button and `CardCmd::SavePage`; it builds and the dialog path writes through `save_page`.
- [ ] Call `tree_pages` from the poll with `settings.tree_pages`; place the switch on the Ghosts page; the settings registry test passes.
- [ ] docs/FORMATS.md: add `pages/` to the Workspace layout (under ADR-0027) and the `page` mark; docs/UI.md: the button.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

The settings key itself (SP-18), tree joining and counting (SP-40), pictures into the Workspace (SP-37, SP-43), sharing or opening pages in a browser, a CLI command.

## Stop and report when
Standard.
