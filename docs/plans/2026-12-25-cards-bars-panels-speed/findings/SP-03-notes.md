# SP-03 notes
- `ghost/director.rs`: `load_runs` (every Workspace), `load_state_of` (one, plus the rest as `Vec<Run>`), `stop_requests(dirs, ws)`, `request_stop(dirs, Option<ws>, ticket)`. `load_state` is gone.
- `crates/core/tests/ghost_pr.rs` added to SP-03's Files: SP-02 added calls of `request_stop` and `stop_requests` there, so the new signatures did not compile without it. Only the Workspace argument changed.
- `another_workspace_leaves_a_run_alone` no longer expects the second Workspace to start nothing: it runs its own run of the same Ticket ID now. It still checks that the first run is unchanged.
- `take_back_stop(None)` still clears the stops of every Workspace.
- A Ghost's folder and branch get `-<workspace hash, 8 hex>` when another Workspace's run holds them (`Worktrees::place`); read the branch from `worktrees.json`, do not rebuild it from the Ticket.
