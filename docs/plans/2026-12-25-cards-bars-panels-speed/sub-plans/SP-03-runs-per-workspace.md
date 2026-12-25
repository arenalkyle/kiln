---
id: SP-03
title: "Ghost runs kept per Workspace: row 65"
kind: code
repo: kiln
model: sonnet
depends_on: [SP-02]
base_sha:
status: todo
---
## Goal
Two Workspaces with the same Ticket ID keep their own Ghost runs and stop requests.

## Read first
Read only these sections. SPEC R-M1; row 65 in `docs/plans/2026-12-25-cards-bars-panels-speed/findings`.
- `crates/core/src/ghost/director.rs:L40-55`
> const STATE_VERSION: u64 = 1;
- `crates/core/src/ghost/director.rs:L423-550`
> /// The saved runs.
- `crates/core/src/ghost/director.rs:L613-709`
>     pub fn new(ws: Workspace, dirs: Dirs, runner: Arc<dyn Runner>) -> Result<Self> {
- `crates/cli/src/ghost.rs:L89-160`
>         GhostCmd::List { json } => {
- `crates/app/src/terminal_area/ghosts.rs:L213-232`
>     fn read(
- `crates/app/src/terminal_area/ghosts.rs:L506-519`
>     pub(super) fn start_ghosts(&mut self, cx: &mut Context<Self>) {
- `crates/app/src/terminal_area/ghosts.rs:L652-658`
>     pub fn stop_ghost(&mut self, ticket: &str) -> Result<(), String> {
- `crates/app/src/phone/api.rs:L350-362`
>     let ticket = body
- `crates/app/src/phone/api.rs:L560-570`
>             .collect();
- `crates/app/src/phone/redact.rs:L20-35`
>             view.dirs.config_dir().to_owned(),
- the `ghosts.json` lines of `docs/FORMATS.md:L795-805`
> ## Ghost director files
- Pattern: `another_workspace_leaves_a_run_alone` in `crates/core/tests/ghost_director.rs`.

## Files
- Modify: `crates/core/src/ghost/director.rs`, `crates/cli/src/ghost.rs`, `crates/app/src/terminal_area/ghosts.rs`, `crates/app/src/phone/api.rs`, `crates/app/src/phone/redact.rs`, `crates/core/src/git/worktree.rs`, `crates/core/src/ghost/mod.rs`, `crates/core/src/ghost/merge.rs`, `crates/core/src/ghost/pr.rs`
- Test: `crates/core/tests/ghost_director.rs`, `crates/app/src/e2e/phone.rs`, `crates/core/tests/ghost_pr.rs` (new signatures)
- Docs: `docs/FORMATS.md`, `docs/CLI.md`

## Interfaces
Consumes (SP-02): `pub fn pr_of<'a>(state: &'a State, run: &'a Run) -> Option<(u64, &'a str)>`.
Produces (SP-04 and SP-05 build on these):
```rust
// ghost/director.rs; `State { runs: BTreeMap<String, Run> }` now holds one Workspace only
pub fn load_runs(dirs: &Dirs) -> Result<Vec<Run>>;                       // every Workspace
pub fn load_state_of(dirs: &Dirs, ws: &Workspace) -> Result<(State, Vec<Run>)>;
pub fn stop_requests(dirs: &Dirs, ws: &Workspace) -> BTreeSet<String>;   // IDs or "*"
pub fn request_stop(dirs: &Dirs, ws: Option<&Workspace>, ticket: &str) -> Result<()>;
fn save_state(dirs: &Dirs, own: &State, elsewhere: &[Run]) -> Result<()>;
```
`take_back_stop` keeps its signature. `load_state` is removed.

File formats:
- `ghosts.json` version 2: `{"v":2,"runs":[<run>, ...]}`, each run naming its `workspace` and `ticket`. Version 1 (a map) still loads; an empty `workspace` counts as the reading one.
- `ghosts-stop.json`: an array whose entries are a string (every Workspace, as before) or `{"workspace":"<key>","ticket":"<id or *>"}`. `request_stop` with `None` writes the string.

## Tests
In `crates/core/tests/ghost_director.rs`.
- `two_workspaces_with_the_same_ticket_id_keep_both_runs` (row 65): a saved run `kiln-1` of Workspace A, then a director of B that runs its own `kiln-1`; `load_runs` returns 2 runs with 2 different `workspace` values.
- `a_stop_in_one_workspace_leaves_the_other_running` (row 65): `request_stop(dirs, Some(a), "kiln-1")`; `stop_requests(dirs, a) == {"kiln-1"}` and `stop_requests(dirs, b)` is empty.
- `a_state_file_of_version_1_loads` (row 65): a file `{"v":1,"runs":{"kiln-1":{...}}}` without `workspace`; `load_state_of(dirs, a)` has exactly the key `kiln-1` with `workspace` equal to A's key, and no run elsewhere.
- `a_stop_file_of_bare_ids_stops_them_in_every_workspace` (row 65): file `["kiln-1"]`; both `stop_requests` are `{"kiln-1"}`.
- `taking_one_ticket_out_of_a_stop_of_all_keeps_other_workspaces_stopped` (row 65): a run of B, `request_stop(dirs, None, "*")`, `take_back_stop` of A's `kiln-1`; `stop_requests(dirs, b)` still contains B's run's ID and `stop_requests(dirs, a)` does not contain `kiln-1`.

## Steps
Root cause: the file and the "elsewhere" map are keyed by Ticket ID, so `save_all` overwrites one Workspace's run with another's.
- [ ] Write the tests; see the first one fail.
- [ ] Change the file, `elsewhere` to `Vec<Run>`, and `STATE_VERSION` to 2, reading 1 and 2 and refusing others. In `Director::facts`, drop a queued candidate only for an own run: another Workspace's ID no longer hides it.
- [ ] Scope the stop file. `take_back_stop(Some(t))` with `*` present replaces it with scoped entries for this Workspace's queued, held and run Tickets and for every other Workspace's runs, then removes `t` for this Workspace and as a bare string.
- [ ] CLI: `stop <ticket>` stops it in the current Workspace; if it has no run there and exactly one other Workspace has, stop it there; if several, fail naming them. `stop` without a Ticket stops everything everywhere. `list` adds `workspace` to `--json`, and a `workspace` column in text only when the runs come from more than one.
- [ ] App and phone pages: show and stop only the runs of the Workspace they show; `start_ghosts` directs only when that Workspace has saved runs.
- [ ] Update the docs.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Error display, quitting and lost runs (SP-04), handing a start to the app (SP-05).

## Stop and report when
Standard.
