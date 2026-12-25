---
id: SP-08
title: "Push and pairing: rows 10, 12 to 15, 60"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal
Push reaches every phone without waiting on the others, says when it fails, never reads or half-writes its key on the wrong path, and Funnel and reachability are taken into account quickly.

## Read first
Read only these sections.
- `docs/plans/2026-12-25-cards-bars-panels-speed/SPEC.md` R-M1 and R-M2; `docs/plans/2026-12-25-cards-bars-panels-speed/decisions/018-minors.md`; rows 10, 12, 13, 14, 15, 60 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings/06c-phone-server.md`.
Each citation below is where a section starts: read that whole function or block, no more.
- LOOK_EVERY; Hub and found are below: `crates/app/src/phone/mod.rs:L29-29`
> const LOOK_EVERY: Duration = Duration::from_secs(60);
- watch_tailscale: `crates/app/src/phone/mod.rs:L139-140`
> fn watch_tailscale(
>     hub: Arc<Hub>,
- paired and notify: `crates/app/src/phone/mod.rs:L428-429`
> pub fn paired(cx: &App) -> bool {
>     cx.try_global::<Phone>()
- status: `crates/app/src/phone/mod.rs:L503-504`
> pub fn status(cx: &App) -> Option<Status> {
>     let phone = cx.try_global::<Phone>()?;
- Vapid::load: `crates/app/src/phone/push.rs:L303-304`
>     pub fn load(path: &Path) -> io::Result<Self> {
>         let unreadable = || io::Error::other("push.json cannot be read and is left as it is.");
- deliver: `crates/app/src/phone/push.rs:L540-541`
> pub fn deliver(
>     items: &[Item],
- vapid: `crates/app/src/phone/pair.rs:L320-321`
>     /// The keys notifications are signed with, kept beside the phones in `push.json`.
>     pub fn vapid(&self) -> io::Result<Vapid> {
- the only caller of paired: `crates/app/src/awake.rs:L147-148`
>         let for_phone = settings
>             .as_ref()
- Pattern: `an_address_that_is_gone_is_forgotten_and_the_phone_stays_paired` in `crates/app/src/phone/push_tests.rs`.

## Files
- Modify: `crates/app/src/phone/mod.rs`, `crates/app/src/phone/push.rs`, `crates/app/src/phone/pair.rs`.
- Test: `crates/app/src/phone/push_tests.rs`, `mod tests` of `mod.rs`.

## Interfaces
- Consumes: `push::Transport::post(..) -> Option<u16>`.
- `push.rs`: `pub struct Failure { pub phone: String, pub status: Option<u16> }` (`phone` is the id); `pub fn deliver(items, open, pairing, vapid, via) -> Vec<Failure>`, one entry at most per phone, `404` and `410` not among them; `pub fn failure_note(failed: &[Failure], names: &dyn Fn(&str) -> String) -> Option<String>`.
- `pair.rs`: `pub fn vapid_path(&self) -> PathBuf`.
- `mod.rs`: `Link` gains `push: Option<String>`, shown by `status` as `note.or(push).or(problem)`; `fn look_after(phones: bool, code: bool) -> Duration` (10 s when either holds, else 60 s), used by `watch_tailscale` in place of `LOOK_EVERY`.

## Tests
- `a_phone_is_reachable_only_while_tailscale_leads_here` (row 10), `mod.rs`: server on, one phone in `phones.json`, fake Tailscale serving the port: `paired` is true; after `hub.found(Ok(route with funnel))` false; after a route with `served: false` false.
- `a_slow_address_holds_up_no_other_phone` (row 12), `push_tests.rs`: two phones; a transport that, for the first endpoint, waits on a barrier released only when the second endpoint was posted to; `deliver` returns (with a 10 s deadline) and both were posted.
- `a_failed_send_is_told` (row 13), `push_tests.rs`: status 413 gives one `Failure { status: Some(413) }` and the note `Could not notify Pixel: the push service answered 413.`; no answer gives `Could not notify Pixel: the push service did not answer.`; 201 gives no note; 410 gives no note and drops the address; three failing phones add ` 2 more phones were not notified either.` to the first.
- `the_key_is_read_by_the_sender_and_a_damaged_one_is_said` (row 15), `mod.rs`: with a subscribed phone and `push.json` holding `x`, `notify` returns, and within 10 s `status().note` contains `push.json cannot be read`; the file still holds `x`.
- `the_link_is_looked_at_often_while_a_phone_can_use_it` (row 60), `mod.rs`: `look_after(false, false)` is 60 s; `(true, false)` and `(false, true)` are 10 s.

## Steps
- [ ] Row 10: root cause, `paired` asks only whether the server runs, so the computer stays awake for phones that cannot reach it. Also require `hub.address().is_some()`. First test.
- [ ] Row 12: in `deliver`, one scoped thread per phone; the items of one phone stay in order; the `Mutex<Pairing>` is never held during a post.
- [ ] Row 13: a status outside 200 to 299 (other than 404, 410) or no answer makes a `Failure` and ends that phone's turn. The sending thread sets `link.push` to `failure_note` (so a later good send clears it) and calls `hub.changed()`.
- [ ] Row 14: `sync_all` the temporary file before persisting `push.json`. Persist with `persist_noclobber`; on "already exists" read the file instead. No failing test: a missing sync cannot be observed without a power cut; say so in the report.
- [ ] Row 15: `notify` takes `vapid_path` under the lock and calls `Vapid::load` inside the `phone-push` thread.
- [ ] Row 60: use `look_after`; a request carrying `Tailscale-Funnel-Request` is already refused at once, so only the watcher's pace changes.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
The API and streams (SP-06, SP-07), the page (SP-09), what a notification says, the file formats of `phones.json` and `push.json`.

## Stop and report when
Standard.
