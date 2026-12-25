---
id: SP-14
title: "Savings report: rows 41 to 46"
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: todo
---
## Goal
The savings report marks every real change and keeps recorded costs, other computers' work on a Ticket and removed Ghost worktrees.

## Read first
Read only these sections. SPEC R-M1 and R-M2, decision 018, rows 41 to 46 of `findings/06h`. Pattern to follow: the unit tests in `savings.rs`.
Each citation below is where a section starts: read that whole function, block or heading section, no more.
- `crates/core/src/savings.rs:L139-139`
> fn watched(settings: &Settings, kit: &str) -> BTreeMap<String, String> {
- `crates/core/src/savings.rs:L189-189`
> pub struct Spend {
- `crates/core/src/savings.rs:L210-210`
> impl Spend {
- `crates/core/src/savings.rs:L385-385`
> fn spend_of(record: Option<&RetroRecord>, counted: Option<&ModelTokens>) -> Option<Spend> {
- `crates/core/src/savings.rs:L427-427`
> fn session_item(seen: &Seen<'_>) -> Option<Item> {
- `crates/core/src/savings.rs:L471-471`
> pub fn report(
- `crates/core/src/savings.rs:L616-616`
>     fn record(start: i64, end: Option<i64>, prompts: u64) -> SessionRecord {
- `crates/core/src/kit.rs:L27-27`
> pub const FILES: [(&str, &str); 5] = [
- `crates/core/src/kit.rs:L221-221`
> pub fn write(dirs: &Dirs, settings: &Settings, of: &KitFor<'_>) -> Result<Kit> {
- `crates/core/src/git/worktree.rs:L40-40`
> struct List {
- `crates/core/src/git/worktree.rs:L177-177`
>     /// A list this build cannot read is an error: writing over it would forget its worktrees.
- `crates/core/src/git/worktree.rs:L333-333`
>     pub fn remove(&self, path: &Path) -> Result<()> {
- `crates/app/src/settings_view.rs:L331-331`
>         if self.errors.is_empty() && self.banner.is_none() {
- `crates/core/src/proposals.rs:L199-199`
> pub(crate) fn project_of(cwd: &str) -> Option<String> {
- `docs/FORMATS.md:L774-774`
> ## Ghost worktrees
- `docs/FORMATS.md:L994-994`
> ## Savings marks
- `docs/CLI.md:L396-396`
> ## Usage

## Files
- Modify: `crates/core/src/savings.rs`, `crates/core/src/kit.rs`, `crates/core/src/git/worktree.rs`, `crates/app/src/settings_view.rs`, `docs/FORMATS.md`, `docs/CLI.md`
- Test: `crates/core/src/savings.rs`, `crates/core/tests/worktrees.rs`

## Interfaces
Nothing crosses sub-plans.
- `pub(crate) fn built_version() -> String` in `kit.rs`: the package version, `-`, the first 12 hex digits of SHA-256 (`sha2`, already a dependency) over every name and text of `FILES`.
- `pub fn observe_change(dirs: &Dirs, before: &Settings, after: &Settings) -> Result<()>`: `observe(before)`, then `observe(after)`.
- `pub fn removed_repo(&self, cwd: &Path) -> Result<Option<PathBuf>>` on `Worktrees`.
- Private: `fn project(dirs: &Dirs, cwd: &str) -> Option<String>` and `fn ticket_item(sessions: &[&Seen<'_>], elsewhere: &[&RetroRecord])`.

## Tests
`crates/core/src/savings.rs`, except the last in `crates/core/tests/worktrees.rs`.
- `the_kit_is_known_by_its_files` (row 41): `observe` with default Settings, then read `savings.toml`: it holds `kit = "0.0.0-` followed by 12 hex digits (today `kit = "0.0.0"`).
- `a_bare_kit_version_is_replaced_without_a_mark` (row 41): `seen.kit` is `0.0.0`; `observe`: no marks.
- `the_first_change_on_the_settings_page_is_marked` (row 42): no file; `observe_change(default, build = "opus")`: one mark `models.build: sonnet -> opus` (today none).
- `work_on_another_computer_counts_for_its_ticket` (row 43): the local Session of `a_ticket_adds_up_its_sessions_and_needs_all_of_them` (project `app`, 30 output, cost 1, ends at hour 9, with its retro) plus one foreign record: `read` `1970-01-01T11:00:00Z`, one usage row of 100 output, cost 7: output `130`, cost `Some(8)`, end hour `11`, project `app`.
- `usage_after_the_retro_adds_to_the_recorded_cost` (row 44): the record has one `claude-opus-5-6` row, input 10, output 1000000, cost `50000000`; counted has input 10, output 1000001: cost `Some(50000020)` (today `Some(20000060)`).
- `rows_of_one_model_are_added_before_the_extra_is_priced` (row 44): rows Main (600 output, cost 30000) and Sub (400 output, cost 20000), counted 1100 output: output `1100`, cost `Some(52000)` (today `Some(22000)`).
- `a_removed_worktree_counts_for_its_repository` (row 45): `worktrees.json` with `"removed": [{"path": <tmp>/data/worktrees/app/kiln-4, "repo": <tmp>/app}]`, `<tmp>/app` exists, the worktree does not: `project` of `<path>/sub` is `<tmp>/app` (today `None`).
- `a_removed_worktree_is_remembered` (row 45): `add`, `remove`: `removed_repo(path.join("src"))` is the main checkout.

## Steps
Root causes:
- Row 41: the Kit mark compares the package version, which is always `0.0.0`.
- Row 42: the first `observe` can run after the change is saved, so it only remembers.
- Row 43: the report walks only the Sessions of this computer's index.
- Row 44: once the counted tokens pass the retro's, the whole recorded cost is replaced by list prices.
- Row 45: a missing folder has no project, and removal forgets the worktree.
- Row 46: neither doc names the mark a saved Script card sets.

- [ ] Row 44 tests red. When counted is larger, start from the record's spend and add, per model and token kind, only what counted has beyond the sum of its rows, at list price. An extra of zero changes nothing.
- [ ] Row 41 tests. `observe` passes `built_version()`; a stored `kit` of exactly `0.0.0` is replaced without a mark.
- [ ] Row 42: add `observe_change` calling only `observe(after)`, see the test fail, fix it. The Settings page calls it with the Settings on disk before saving (the new ones if they cannot be read).
- [ ] Row 45 tests red against stubs. `remove` keeps `{path, repo}` under an optional `removed` list in `worktrees.json` (same version, one entry per path). `project` is `project_of(cwd)`, else `project_of` of the removed worktree holding `cwd`.
- [ ] Row 43: add the parameter unused, red, then use it. Records whose Session is not in the index and whose `ticket` is a Done Ticket add their spend and difficulty; their `read` time widens the Ticket's start and end. The project still comes from local Sessions only.
- [ ] Docs. FORMATS: `removed` under Ghost worktrees; under Savings marks the `kit` form, the Settings page comparison, and that a saved Script card adds a mark. CLI: the Script card mark; a removed Ghost worktree counts for its repository; other computers' retro records count for a Ticket, not as Sessions.
- [ ] Check: `rg -c -i "script card" docs/FORMATS.md docs/CLI.md` lists both files.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Rows 38 to 40. No change to any Workspace file format.

## Stop and report when
Standard.
