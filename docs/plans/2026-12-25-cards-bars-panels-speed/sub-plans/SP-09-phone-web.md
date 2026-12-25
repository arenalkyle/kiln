---
id: SP-09
title: "Phone page: rows 81 to 83, 85"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-07]
base_sha:
status: todo
---
## Goal
On the phone page an urgent card arrives at the top without moving what the user types in, answered cards do not stay above urgent ones, a busy server does not grey the page, and pictures can be enlarged.

## Read first
Read only these sections.
- `docs/plans/2026-12-25-cards-bars-panels-speed/SPEC.md` R-M1 and R-M2; `docs/plans/2026-12-25-cards-bars-panels-speed/decisions/018-minors.md`; rows 81, 82, 83, 85 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings/06d-phone-web.md`.
Each citation below is where a section starts: read that whole function or block, no more.
- sync: `crates/app/src/phone/web/app.js:L65-66`
> function sync(box, items) {
>   const old = new Map([...box.children].map((c) => [c.dataset.key, c]));
- picture and evidence: `crates/app/src/phone/web/app.js:L213-214`
> function picture(card, slot, name) {
>   return h("figure", {},
- renderNeeds: `crates/app/src/phone/web/app.js:L329-330`
> function renderNeeds() {
>   const cards = state.cards.filter((c) => !done.has(c.id));
- connect and ask: `crates/app/src/phone/web/app.js:L594-595`
> function connect() {
>   close();
- picture styles: `crates/app/src/phone/web/app.css:L44-45`
> .pictures { display: flex; gap: 8px; flex-wrap: wrap; }
> .pictures figure { flex: 1 1 140px; margin: 4px 0; }
- harness, the fake: `crates/app/src/phone/web_tests.rs:L20-21`
> struct Fake {
>     /// Kiln cannot be reached.
- harness, Page: `crates/app/src/phone/web_tests.rs:L232-233`
> /// One page of the browser, driven over DevTools.
> struct Page {
- the browser test: `crates/app/src/phone/web_tests.rs:L377-378`
> #[test]
> fn the_page_in_a_browser() {
- There is no JavaScript test runner: the page is tested by `crates/app/src/phone/web_tests.rs` in a real Chrome, Edge or Chromium, and skips without one.

## Files
- Modify: `crates/app/src/phone/web/app.js`, `crates/app/src/phone/web/app.css`, `docs/UI.md` (a short paragraph on the phone page: order, urgent arrivals, pictures).
- Test: `crates/app/src/phone/web_tests.rs`.

## Interfaces
- Consumes: the globals `state`, `render()`, `connect()`; SP-07's ghost `allowed` is unrelated.
- `app.js`: `function sync(box, items)` keeps its signature; new `function enlarge(img)` opening one shared `<dialog class="viewer">`.
- `web_tests.rs`: move the set-up of `the_page_in_a_browser` (listener, fake, browser, paired page at 390 x 844) into `fn paired_page() -> Option<(Browser, Page, Arc<Mutex<Fake>>, tempfile::TempDir)>`, used by all tests.

## Tests
- `an_urgent_card_never_moves_what_is_typed_in` (row 81), `web_tests.rs`: focus the textarea of `c1`, type `abc`, caret at 1; record its `getBoundingClientRect().top`; `state.cards.push({...c1, id: "c3", created: "2026-01-02T10:00:00Z", urgent: true})` with `c1.urgent` false, then `render()`: `#needs article` keys start `card-c3`; the top differs by less than 1 px; `document.activeElement` is the same node; value `abc`, `selectionStart` 1; `#said` reads `New urgent card above.`.
- `an_answered_card_falls_below_the_urgent_ones` (row 82), `web_tests.rs`: with `c2` urgent and `c1` not, answer `c1`: the first article is `card-c2`, and `done-c1` comes after the session item.
- `busy_streams_never_grey_the_page` (row 83), `web_tests.rs`: watch `body` for the class `stale` with a `MutationObserver`; set the fake `full`; call `connect()`; wait for status containing `Live updates are busy`; the watcher saw no `stale`.
- `a_picture_opens_large_and_closes_by_keyboard` (row 85), `web_tests.rs`: a card with `evidence.image: true` (fake serves a 1 x 1 PNG): the control's `aria-label` is `Enlarge Picture of: <title>`; pressing it gives `dialog[open].viewer` with an `img` of the same `src`; a `Escape` key sent through `Input.dispatchKeyEvent` closes it and focus is back on the control.

## Steps
- [ ] Row 81: root cause, while the keyboard is in the box `sync` appends every new element at the end. Write the first test and see it fail on the order.
- [ ] While focus is inside: find the child holding it (the anchor) and never detach it; insert the elements that precede it in the new order before it, the others after it. Then `window.scrollBy(0, after - before)` of the focused element's top. Set `overflow-anchor: none` on `body` so Chrome does not correct twice. When an urgent card not shown before lands above the anchor, set `#said` to `New urgent card above.`.
- [ ] Row 82: list order is lost notes, urgent open cards, waiting Sessions, then non-urgent open cards and answered folds sorted together by the existing order (a fold counts as not urgent).
- [ ] Row 83: in `events.onerror`, when `readyState` is `CLOSED` call `ask(1)` only; `ask` already greys the page when the state cannot be read. Otherwise call `disconnected()` as now.
- [ ] Row 85: the picture becomes a button around the `img` (44 px high at least). The dialog fills the screen, has a `Close` button, closes on Escape and on a tap beside the picture; a tap on the picture switches between fitted and actual size (scrollable). No animation under `prefers-reduced-motion`.
- [ ] Update `docs/UI.md`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Server changes (SP-06, SP-07), result cards (SP-46), the Ghosts, Todo and Usage views.

## Stop and report when
Standard.
