# SP-14 notes

- `kit::built_version()` is `pub(crate)`; only the savings mark uses it. The Kit folder name under `<data>/kit/` is unchanged.
- `settings_view.rs`: only `save` changed; it reads the disk Settings once and calls `savings::observe_change` (SP-20, SP-23, SP-25 edit this file later).
- `worktrees.json` has an optional `removed` list of `{repo, path}`; `Worktrees::removed_repo(cwd)` reads it.
- `savings.rs`: `ticket_item(sessions, elsewhere)` takes the retro records of Sessions this computer's index does not have.
- Minor: two repositories with the same folder name and Ticket ID share a worktree path, so a removed one's old Sessions can count for the other.
- Minor: a Ghost worktree folder deleted by hand still has no project.
- Minor: `observe_change` is two separately locked calls; a Session start between them could add a spurious mark.
- Minor: the Settings page call and the grouping in `report()` are untested.
