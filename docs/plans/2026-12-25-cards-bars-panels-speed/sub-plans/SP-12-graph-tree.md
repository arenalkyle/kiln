---
id: SP-12
title: "Ticket tree: rows 75, 77 to 80"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-11]
base_sha:
status: todo
---
## Goal
The Ticket tree never moves under the user, does no needless work, and its buttons and chevrons are right.

## Read first
Read only these sections. SPEC R-M1 and R-M2, decision 018, rows 75 and 77 to 80 of `findings/06e`. Pattern to follow: the unit test `folding_hides_a_branch_and_a_finished_one_starts_folded`.
Each citation below is where a section starts: read that whole function, block or heading section, no more.
- `crates/app/src/graph_tree.rs:L56-56`
> fn load(ws: &Workspace, dirs: &Dirs, settings: &Settings) -> kiln_core::Result<Loaded> {
- `crates/app/src/graph_tree.rs:L151-151`
> pub(crate) fn card_pulls(area: &TerminalArea) -> Vec<(Pull, PrFacts, String)> {
- `crates/app/src/graph_tree.rs:L222-222`
> fn shown(
- `crates/app/src/graph_tree.rs:L245-245`
> pub struct GraphTree {
- `crates/app/src/graph_tree.rs:L452-452`
>     pub(crate) fn details(
- `crates/app/src/graph_tree.rs:L574-574`
>     fn line(
- `crates/app/src/graph_tree.rs:L675-675`
> impl Render for GraphTree {
- `crates/app/src/graph_tree.rs:L816-816`
>     fn folding_hides_a_branch_and_a_finished_one_starts_folded() {
- `crates/core/src/pr_card.rs:L167-167`
> pub fn new_card(workspace: impl Into<String>, facts: &PrFacts) -> Card {
- `crates/core/src/pr_card.rs:L196-196`
> pub fn raise(
- `crates/core/src/cards.rs:L503-503`
>     pub fn load(&self) -> Result<CardLog> {
- `crates/app/src/e2e/graph.rs:L20-20`
> #[test]
- `docs/UI.md:L77-77`
> ## Ghosts panel

## Files
- Modify: `crates/app/src/graph_tree.rs`, `docs/UI.md` (Ghosts panel Tree view)
- Test: unit tests in `crates/app/src/graph_tree.rs`, and `crates/app/src/e2e/graph.rs`

## Interfaces
Consumes: `GraphTree::details(node, cards, as_graph, zoom: f32, cx)` from SP-11. Produces nothing across sub-plans. `graph(&self, area, cards)` keeps its signature (graph tabs use it). Private:
- `first: HashMap<TicketId, bool>`, `fn remember(graph: &Graph, first: &mut HashMap<TicketId, bool>)`, and `shown(graph, chosen, first)`.
- `fn pulls_of(cards: &[Card])`, returning what `card_pulls` returns today.
- `fn buttons(session: bool, pull: bool, tickets: bool, as_graph: bool) -> Vec<&'static str>`, naming the offered buttons in order.
- `fn fold_mark(folded: bool, id: &str) -> (&'static str, &'static str, String)`: icon, tooltip, screen-reader name.
- A cache `Built` (inputs `agents` and card pulls, `graph: Rc<Graph>`, rows), a `stale` flag, and a `cfg(test)` count `builds`.

## Tests
`crates/app/src/graph_tree.rs` unit tests, except `an_unchanged_tree_is_not_rebuilt` in `crates/app/src/e2e/graph.rs`.
- `a_branch_does_not_fold_by_itself_while_shown` (row 75): tickets `kiln-1`, `1.1` under it, `1.1.1` under `1.1`, `1.2`, none Done; `remember`; then mark `1.1` and `1.1.1` Done: the visible rows are `kiln-1, kiln-1.1, kiln-1.1.1, kiln-1.2` (today `kiln-1.1.1` is missing). A `chosen` fold of `kiln-1.1` still hides `kiln-1.1.1`.
- `an_unchanged_tree_is_not_rebuilt` (row 77): Ghosts panel tree, wait for its lines, note `builds`; notify the terminal area and settle: `builds` is unchanged; `fold` a branch: one more.
- `the_ticket_button_needs_tickets` (row 78): `buttons(false, false, false, true)` is `["Open as graph"]`; `buttons(true, true, false, false)` is `["Open Session", "Pull request"]`; `buttons(true, true, true, false)` is `["Open Session", "Pull request", "Ticket"]`.
- `the_newest_card_speaks_for_a_pull_request` (row 79): two `pr_card::new_card` cards for `kiln-1`, PR 4: `a` resolved with text `Some(CLOSED)`, then `b` open: one entry, card `b`, `PullState::Open` (today two, `a` first).
- `a_chevron_names_its_ticket` (row 80): `fold_mark(true, "kiln-1.1")` gives the right-chevron icon, `"Unfold"`, `"Unfold kiln-1.1"`; `fold_mark(false, "kiln-1")` the down-chevron, `"Fold"`, `"Fold kiln-1"`.

## Steps
Root causes:
- Row 75: the default fold is recomputed from `row.finished` on every frame.
- Row 77: render rebuilds the card pulls, the graph and the rows on every frame, animation frames included.
- Row 78: "Ticket" is offered with Tickets off, where opening it does nothing (see `crates/app/src/app.rs`).
- Row 79: `card_pulls` lists cards oldest first and `details` takes the first match.
- Row 80: the chevron has only the tooltip "Fold" or "Unfold".

- [ ] Row 75: add `remember` and the third `shown` argument with today's behaviour, see the test fail, then resolve a fold as `chosen`, else `first`, else `finished`. Fill `first` for rows with children only when absent. Clear it when a new read loop starts (the tree was not being looked at) and when the Workspace changes. `lines` and `fold` pass it too.
- [ ] Row 79: extract `pulls_of` with today's behaviour, see the test fail, then keep only the newest card per Ticket and `facts.pr()`.
- [ ] Row 78: extract `buttons`, red, then leave out "Ticket" unless `area.tickets_enabled()`; `details` draws from that list.
- [ ] Row 80: add `fold_mark`, red against today's name; the chevron gets `.accessibility_label(name)` and `.aria_expanded(!folded)`.
- [ ] Row 77: add `builds` and the test, see it fail. The area observer only sets `stale`. A change of `loaded` or `chosen` drops the cache. When stale, compare agents and card pulls with the cached ones and rebuild only if they differ.
- [ ] In `docs/UI.md`: no branch folds or unfolds by itself while looked at; "Ticket" only with Tickets on.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Graph tabs (SP-11). Which branches start folded, and the look of the tree, stay as they are.

## Stop and report when
Standard.
