# SP-14 notes

- `kit::built_version()` is `pub(crate)`; only the savings mark uses it. The Kit folder name under `<data>/kit/` is unchanged.
- `settings_view.rs`: only `save` changed; it reads the disk Settings once and calls `savings::observe_change` (SP-20, SP-23, SP-25 edit this file later).
- `worktrees.json` has an optional `removed` list of `{repo, path}`; `Worktrees::removed_repo(cwd)` reads it.
- `savings.rs`: `ticket_item(sessions, elsewhere)` takes the retro records of Sessions this computer's index does not have.
