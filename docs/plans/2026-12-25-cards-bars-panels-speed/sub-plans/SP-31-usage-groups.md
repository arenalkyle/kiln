---
id: SP-31
title: "Usage per repository and Ticket: also rows 38, 40"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: done
---
## Goal

`core` groups usage by repository and by top-level Ticket, a removed account's figures no longer count, and a learned account is no longer dropped and reread.

## Read first

Read only these sections. Spec: R-U1, R-U2, decision 034.

- `crates/core/src/usage.rs:L255-291`
> pub struct Periods {
- `crates/core/src/usage.rs:L416-430`
> fn learn(accounts: &mut BTreeMap<String, String>, dirs: Option<&Dirs>, session: &str) -> String {
- `crates/core/src/usage.rs:L644-775`
> pub fn prune(&mut self, now: OffsetDateTime) {
- `crates/core/src/usage/limits.rs:L354-398`
> pub(super) fn accounts(&self) -> impl Iterator<Item = &str> {
- `crates/core/src/retro/facts.rs:L26-59`
> pub const PRICES_DATE: &str = "2026-12-24";
- `crates/core/src/retro/facts.rs:L228-240`
> pub(crate) fn list_cost_micros(model: &str, tokens: &TokenCounts) -> Option<u64> {
- `crates/core/src/session/mod.rs:L80-95`
> pub enum Binding {
- `crates/core/src/session/mod.rs:L167-205`
> pub struct SessionRecord {
- `crates/core/src/index/query.rs:L15-27`
> pub struct IndexedTicket {
- `crates/core/src/ticket/id.rs:L55-95`
> pub fn parse(text: &str) -> Result<Self> {
- Test helpers: `crates/core/src/usage/tests.rs:L694-752`
> fn session_in(dirs: &Dirs, id: &str, account: Option<&str>) {
- Pattern to follow (pure functions over records): `crates/core/src/savings.rs`.

## Files

- Create: `crates/core/src/usage_groups.rs`
- Modify: `crates/core/src/usage.rs`, `crates/core/src/usage/limits.rs`
- Wiring: `crates/core/src/lib.rs`
- Test: a test module in `usage_groups.rs`, and `crates/core/src/usage/tests.rs`
- Docs: `docs/FORMATS.md` (the `usage.json` accounts text near L985)

## Interfaces

Consumes: `retro::list_cost_micros`, `retro::TokenCounts`.

Produces:

```rust
// usage_groups.rs
pub struct GroupUse { pub label: String, pub today: Tokens, pub week: Tokens, pub cost_today: Option<u64>, pub cost_week: Option<u64> }
pub fn by_repository(report: &UsageReport, sessions: &[SessionRecord], repo_of: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<GroupUse>;
pub fn by_parent_ticket(report: &UsageReport, sessions: &[SessionRecord], tickets: &[IndexedTicket]) -> Vec<GroupUse>;
```

`repo_of` takes a Session's `cwd` and returns the main checkout of its repository.

Cost: per Session and model, `Tokens` maps to `TokenCounts` (`cache_creation` to `cache_write`). Usage keeps one cache-write count, so all cache writes take the 5-minute price; 1-hour writes and long-prompt pricing are underestimated. A group's cost is the sum of its priced models, `None` when none is priced or it has no tokens in that period.

## Tests

- `a_worktree_counts_for_its_main_checkout` (R-U1), in `usage_groups.rs`: two Sessions, cwd in the checkout and in a worktree, `repo_of` returns the same checkout `/code/kiln`; each uses on `claude-opus-5-6` input 1000, output 100, cache_creation 400, cache_read 10000 today; one row `"kiln"`, `week.total()` 23000, `cost_today == cost_week == Some(20000)`.
- `work_outside_a_repository_is_one_row` (R-U1), same file: one Session with `repo_of` `None` gives the row `"No repository"`; one without a record gives the row `"Other Workspaces"`.
- `two_repositories_with_one_name_show_their_parent` (R-U1), same file: checkouts `/work/kiln` (input 2000) and `/play/kiln` (input 1000); labels in order `["work/kiln", "play/kiln"]`, costs `Some(8000)`, `Some(4000)`.
- `only_a_grandchild_worked_on_lists_the_top_ticket_once` (R-U2), same file: one Session bound to `kiln-1.2.3`, listed twice in `sessions`, input 1000; one row `"kiln-1 · Title"`, `week.input` 1000.
- `a_deleted_ticket_shows_its_id` (R-U2), same file: bound to `kiln-7.1`, `tickets` empty; label `"kiln-7 · deleted"`.
- `six_days_ago_counts_and_eight_does_not` (R-U2), in `usage/tests.rs`: transcripts of two Ticket Sessions dated 6 and 8 days before `now`, through `report(now)` then `by_parent_ticket`; only the first Ticket's row, `today.total()` 0, `cost_today` `None`.
- `a_removed_account_counts_nowhere` (row 38), same file: settings file without accounts, a Session learned as `acct-1`; `report(now)` has `total.week.total()` 0 and no key `Some("acct-1")`; with the account added back both return.
- `a_learned_account_survives_prune` (row 40), same file: `session_in(dirs, id, Some("acct-1"))`, refresh with a missing transcript, `prune(now)`; `store.account(id)` is `"acct-1"`.

## Steps

- [ ] Row 40 first. Root cause: `prune` drops the learned account of a Session with neither samples nor a statusline reading, so `learn` rereads its event log at every poll. Write the reproduction, then also retain entries whose log `events_dir()/{id}.jsonl` exists.
- [ ] Row 38: in `UsageStore::report`, when `dirs.settings_file()` exists and loads, samples, readings and limits of an account that is not in Settings count nowhere: not in `accounts`, `total`, `sessions`, models or cost. A missing or unreadable file keeps everything. Delete nothing from `usage.json`.
- [ ] `by_repository`: group the report's `sessions` by `repo_of(cwd)`; no repository goes to `"No repository"`, and a Session this Workspace has no record of goes to `"Other Workspaces"` (the report covers the whole computer, `Index::sessions` one Workspace). Label is the folder name; when two checkouts share it, `parent/name` for both.
- [ ] `by_parent_ticket`: only `Binding::Ticket` Sessions. The top Ticket is found by walking up: the `parent` field of a listed Ticket, else `TicketId::parent()`, stopping on a cycle. Label `"<id> · <title>"`, or `"<id> · deleted"` when not listed.
- [ ] Both: each report Session counts once; rows with no tokens in 7 days are left out; sort by `cost_week` descending (`None` last), then 7-day tokens descending, then label.
- [ ] Update `docs/FORMATS.md`: a removed account's figures are kept until they age out but shown and counted nowhere.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

The panel, repository lookup with git and reading the index (SP-32). Where "today" begins stays as the report has it.

## Stop and report when
Standard.
