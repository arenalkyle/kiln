---
id: SP-07
title: "Phone starts, log and streams: rows 57, 59, 62, 63, 73"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-06]
base_sha:
status: done
---
## Goal
Every action from a phone is logged, one phone cannot take every stream, a race on the same option names who answered, and a phone can allow a Ghost's Ticket with the same yes as the app.

## Read first
Read only these sections.
- `docs/plans/2026-12-25-cards-bars-panels-speed/SPEC.md` R-M1 and R-M2; `docs/plans/2026-12-25-cards-bars-panels-speed/decisions/018-minors.md`; rows 57, 59, 63, 73 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings/06c-phone-server.md`; row 62 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings/06x-to-run-2.md`.
Each citation below is where a section starts: read that whole function or block, no more.
- act and record: `crates/app/src/phone/api.rs:L121-121`
> fn act<T: Send + 'static>(
- needs_second to start_ghost: `crates/app/src/phone/api.rs:L230-231`
> fn needs_second(card: &Card, option: &str) -> bool {
>     pr_card::is_pr(card) && [pr_card::MERGE, pr_card::DISCARD].contains(&option)
- sections: `crates/app/src/phone/api.rs:L547-548`
> /// Everything a phone reads, by section. A section that cannot be read is left out.
> pub fn sections(view: &PhoneView) -> Vec<(&'static str, Value)> {
- the POST routes: `crates/app/src/phone/api.rs:L694-695`
> fn post(hub: &Hub, phone: &Device, parts: &[&str], body: &Value) -> Result<Reply, Reply> {
>     match parts {
- Place: `crates/app/src/phone/events.rs:L29-30`
>     pub fn take(open: &Arc<AtomicUsize>) -> Option<Self> {
>         open.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
- the stream route: `crates/app/src/phone/server.rs:L274-275`
>         ("GET", "/api/events") => match (Place::take(&hub.streams), request.token()) {
>             (Some(place), Some(token)) => {
- request_agent_ready; ghost_state is above it: `crates/core/src/ticket/agent_ready.rs:L201-202`
> pub fn request_agent_ready(
>     dirs: &Dirs,
- ghost: `crates/app/src/phone/web/app.js:L376-377`
> function ghost(run) {
>   const of = `ghost-${run.ticket}`;
- wanted and show: `crates/app/src/phone/web/app.js:L469-470`
> /** The card, Session or Ghost a pressed notification is about, until it is on screen. */
> let wanted = location.hash.slice(1);
- the pattern, the race test: `crates/app/src/e2e/phone.rs:L414-415`
> fn a_card_answered_on_both_sides_at_once_counts_once() {
>     let mut h = Harness::new("phone-overlap");

## Files
- Modify: `crates/app/src/phone/api.rs`, `crates/app/src/phone/events.rs`, `crates/app/src/phone/server.rs`, `crates/app/src/phone/mod.rs` (type of `Hub::streams`), `crates/app/src/phone/web/app.js`, `docs/FORMATS.md` (section "Phone server": route `POST /api/ghosts/allow`, stream cap, `phone.jsonl` `pending` and the whats `start ghost`, `ask to allow`).
- Test: `crates/app/src/e2e/phone.rs`, `mod tests` in `api.rs` and `events.rs`, `crates/app/src/phone/web_tests.rs`.

## Interfaces
- Consumes: `kiln_core::ticket::{ghost_state, request_agent_ready, is_agent_ready_request, AGENT_READY_YES}`; SP-06's `of_workspace`.
- `events.rs`: `const MOST: usize = 4; const PER_PHONE: usize = 2; pub type Streams = Arc<Mutex<Vec<String>>>; pub fn Place::take(open: &Streams, phone: &str) -> Option<Place>`.
- `api.rs`: `fn logged<T>(dirs: &Dirs, phone: &Device, what: &str, target: &str, more: Value, done: Result<T, Reply>) -> Result<T, Reply>`; it records on `Ok`, and on a `202` with `"pending": true`, else nothing.
- Route `POST /api/ghosts/allow` `{"ticket"}` returns `{"card":"<id>"}`. It refuses `404` without a run of the open Workspace, calls `request_agent_ready(dirs, ws, ticket, None)` (which names repository and folder and returns the open card when one exists) and logs `ask to allow`.
- A Ghost in `sections` gains `"allowed": bool` (`ghost_state(..).allowed`; `false` when the Ticket file cannot be read).
- `needs_second` is also true for `AGENT_READY_YES` on an `is_agent_ready_request` card. That answer goes through the app's `answer_card_telling`, so it is the app's own yes, and core refuses it when repository or folder changed since the card was made.

## Tests
- `a_202_is_logged_as_pending` (rows 57, 73), `api.rs`: `logged` with a `202` for `start ghost` / `TIX-1` writes one `phone.jsonl` line with `"what":"start ghost"`, `"target":"TIX-1"`, `"pending":true`; with `Ok` one line without `pending`; with a `409` no line.
- `one_phone_takes_at_most_two_streams` (row 59), `events.rs`: phone `a` gets two places and `None` for a third; `b` gets two; `c` gets `None` (four open); after dropping one of `a`'s, `c` gets one.
- `the_same_option_on_both_sides_names_who_was_first` (row 62), `e2e/phone.rs`: as the race test with app first and both choosing option `1`: status 409, body `"error":"This card is already answered."`, `answered.by` `Kiln on the computer`; the card has no `answered_from`.
- `a_phone_allows_a_ghosts_ticket_on_the_second_press` (row 63), `e2e/phone.rs`: a stopped run whose yes was revoked is listed with `"allowed":false`; `allow` gives 200 and a card ID whose body has `- Repository: app` and `- Folder: ` plus the folder's name only; answering it with `AGENT_READY_YES` (`"yes"`) once gives `{"confirm":..,"within":30}` and `is_agent_ready` is false; with `confirm` it is true.
- `a_ghost_not_allowed_offers_allow_not_start` (row 63), `web_tests.rs`: with `state.ghosts` set to one stopped run with `allowed:false` and `render()` called, the article has a button `Allow…` and none reading `Start`; pressing it posts `("/api/ghosts/allow", {"ticket":"TIX-9"})`.

## Steps
- [ ] Rows 57, 73: root cause, `record` runs only after `Ok`, so a `202` leaves no line. Add `logged`, use it in `answer`, `put_aside`, `start_ghost` (both waits), `todo_write`; `record` takes `&Dirs`. See the first test fail, then pass.
- [ ] Row 59: replace the counter with `Streams`; two per phone leaves room for a reconnect and a second phone.
- [ ] Row 62: write the race test first. Expected cause: the app's queue drops the repeat (`409` "This is being done already.") while the card is still open. In `answer`, on that refusal look at the card every 100 ms for at most `APP_TIME` and answer `answered(..)` once it is closed. If the test passes unchanged, keep it and report row 62 closed as not reproducible.
- [ ] Row 63: add the route, `allowed` and `needs_second`.
- [ ] Page: a run that would show Start but is not `allowed` shows `Allow…` instead (accessible name `Allow <ticket>`). On the answer set `wanted = "card-<id>"` and call `show()`, so the page goes to the card that names repository and folder. The stream may deliver the card later; `show` already waits in `wanted`.
- [ ] Update `docs/FORMATS.md`.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Redaction (SP-06), push and Funnel timing (SP-08), list order, reconnect and pictures on the page (SP-09), the meaning of a yes for a Ticket tree (SP-34).

## Stop and report when
Standard.
