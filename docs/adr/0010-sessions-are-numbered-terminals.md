# Sessions are numbered terminals; no worktrees or saved layouts

A Session is any numbered terminal in Kiln, running Claude or a plain shell. A Ticket is an optional link, not a requirement. The rest of what a Session shows (number, folder, branch, repositories worked in) follows the terminal. Decisions and their sources: [`UI-OVERHAUL.md`](../UI-OVERHAUL.md).

Removed (the "no layout restore" part is replaced by [ADR-0017](0017-restore-last-sessions.md)):

- **Kiln's worktree feature**: the "Use worktree" option, the worktree core code, `kiln worktree`, the `worktrees_dir` setting and the shared-checkout card. A worktree the user or their agent makes is an ordinary repository path: snapshots and diffs work in it.
- **Saved layouts and layout restore.** Terminals and split arrangement are never restored after Kiln quits. Open document and diff tabs are still remembered.

This replaces the worktree and shared-checkout parts of [ADR-0005](0005-git-snapshots.md). Its snapshots and diffs stand.

## Considered Options

- **Keep a Session as one agent run on one Ticket**: rejected; most work starts as a terminal, and asking for a Ticket or a worktree first is friction.
- **Keep worktrees as an option**: rejected; agents make their own worktrees when they need one, and a second mechanism in Kiln only adds a choice at every start.
- **Keep layouts**: rejected; restoring a split restores shells without their state, which looks like the old work and is not.

## Consequences

- Existing data still loads. `worktrees_dir` in `settings.toml` is kept as an unknown key and ignored; the `worktree` field of `session_started` is ignored; shared-checkout cards in `cards.jsonl` are not shown; files in `layouts/` are left alone and not read. Worktrees and `kiln/<ticket>` branches Kiln made stay where they are; remove them with `git worktree remove`.
- `ui.json` moves to version 3 and holds the open tabs.
- A new Session takes the lowest free number, so a number names a Session only while its terminal lives; what outlives it uses the Ticket or the end of the Session's ID.
- The event log and snapshot formats do not change otherwise. They record agent runs; a shell Session has no record.
