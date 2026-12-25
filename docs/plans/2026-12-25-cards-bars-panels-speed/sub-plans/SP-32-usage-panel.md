---
id: SP-32
title: The new usage panel
kind: code
repo: kiln
model: sonnet
depends_on: [SP-20, SP-31]
base_sha:
status: todo
---
## Goal

The usage panel replaces its Session rows with a Repositories group and a Tickets group in four separated columns, read off the UI thread.

## Read first

Read only these sections. Spec: R-U1, R-U2, decision 034.

- `crates/app/src/usage_panel.rs:L26-197`
> use crate::status_bar_model::{percent_of, short_model};
- `crates/app/src/usage_panel.rs:L225-497`
> fn pair_rows(what: &str, pair: &Pair) -> Vec<Row> {
- `crates/app/src/usage_panel.rs:L497`
> #[cfg(test)]
- `crates/core/src/usage.rs:L294-297` (`format_cost` already writes `~$`)
> pub fn format_cost(micros: u64) -> String {
- `crates/core/src/git/mod.rs:L200-220`
> pub fn main_checkout(&self) -> PathBuf {
- `crates/core/src/index/sessions.rs:L559-567`
> /// Sessions of this Workspace, newest first.
- `crates/core/src/index/mod.rs:L363-395`
> pub fn open(ws: &Workspace, dirs: &Dirs) -> Result<Self> {
- `docs/UI.md:L107`
> A click on the tokens or the models grows the usage table out of the bar (`app/src/usage_panel.rs`): for today, the 5-hour window and 7 days, a row per model and then per Session with its models, with columns in, out, cache read, efficiency and cost (about). Claude Code reports a Session's cost only as one total, so it stands beside the Session's name. With more than one account the table has a part per account, each headed by its name behind the same edge. Esc, a second click or a click outside closes it; it, the check log and the card panel are never open together.
- Pattern to follow for reading in the background: `load` and `load_changes` in `usage_panel.rs`.

## Files

- Modify: `crates/app/src/usage_panel.rs`
- Test: its test module, `crates/app/src/e2e/status_bar.rs`
- Docs: `docs/UI.md` (the usage table text)

## Interfaces

Consumes (SP-31): `GroupUse { label, today, week, cost_today, cost_week }`, `by_repository(report, sessions, repo_of)`, `by_parent_ticket(report, sessions, tickets)`. Consumes (SP-20): `TerminalArea::account_names(&self) -> &[AccountName]`. Consumes: `retro::PRICES_DATE`.

Produces (private):

```rust
struct Group { title: &'static str, empty: &'static str, rows: Vec<GroupRow> }
struct GroupRow { label: String, cells: [String; 4] }   // today tokens, today cost, 7-day tokens, 7-day cost
fn group_of(title: &'static str, empty: &'static str, uses: Vec<GroupUse>) -> Group;
fn load_groups(ws: &Workspace, dirs: &Dirs, report: &UsageReport) -> Result<[Group; 2], String>;
```

## Tests

- `a_group_row_has_four_figures` (R-U1), in `usage_panel.rs`: today input 1000 and output 100, week input 11000 and output 500, `cost_today` `Some(10000)`, `cost_week` `Some(1_234_000)`; cells `["1.1k", "~$0.01", "12k", "~$1.23"]`.
- `nothing_today_is_a_dash` (R-U1), same file: today zero tokens, `cost_today` `None`, week input 500 with `cost_week` `None`; cells `["–", "–", "500", "–"]`.
- `the_table_has_no_session_rows` (R-U1), same file: a report with one Session that used `claude-opus-5-6` today; `table()` rows of "Today" are one, the model's, and no label starts with `"Session "`.
- `the_panel_lists_repositories_and_tickets` (R-U1, R-U2), in `e2e/status_bar.rs`: a Claude Session with usage in a repository, bound to a Ticket; open the panel and wait; both groups have one row, named after the repository folder and the Ticket.
- `an_unread_index_says_why` (R-U1), in `usage_panel.rs`: `load_groups` with an index that cannot be opened returns `Err` with a non-empty message.

## Steps

- [ ] Remove the Session rows from `table()` and what only they used; update the old test that expects them. The model sections per account and Changes stay; `by_account` names parts from `account_names`, and its doc comment drops "removed since".
- [ ] `load_groups`: open the index and `sync()` it, so a new Ticket does not read "deleted"; take `sessions()` and every Ticket; `repo_of` is `repo_info(cwd)` then `main_checkout()`, cached per cwd; a folder that is gone gives `None`. It runs in `background_spawn` with `load_changes`, on each opening, with a clone of the report. No file or git call on the UI thread.
- [ ] Draw "Repositories" and then "Tickets" above the model sections. Groups cover all accounts together. Each has a fixed heading: its title, a line "Today" and "7 days" over their two columns, and a line "Tokens", "Cost", "Tokens", "Cost". Only the rows below scroll (at most 5 rows of 22 px visible), so headings stay. The model sections and Changes share one scroll of at most 160 px below.
- [ ] Width stays 520. The four figure columns are `CELL` wide and right-aligned, each with a 1 px left rule in the border colour; the rule between the two days is 2 px. The name takes the rest, on one line, cut with an ellipsis, full name in a tooltip.
- [ ] Both "Cost" headings have the tooltip "About: list prices of <PRICES_DATE>. Cache writes at the 5-minute price."
- [ ] States: before the first read a group says "Reading…"; a later opening keeps the old rows until the new ones arrive. On error both say "Not read: <why>". Empty texts: "No usage in the last 7 days." (Repositories) and "No Tickets worked on in the last 7 days." (Tickets).
- [ ] Update `docs/UI.md`: groups, columns, headings, states; no Session rows.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope

Grouping, prices and removed accounts (SP-31); limits and meters in the status bar (SP-25); account naming itself (SP-20).

## Stop and report when
Standard.
