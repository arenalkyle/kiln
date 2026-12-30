# Git snapshots

The worktree and shared-checkout parts below are superseded by [ADR-0010](0010-sessions-are-numbered-terminals.md).

[ADR-0032](0032-session-diff-per-worktree.md) amends this: the diff sidebar shows worktrees, not snapshots.

A Session's diff comes from two git snapshots Kiln takes itself: one just before the agent is spawned and one when the Session ends (the main agent's `SessionEnd`, the terminal exiting, or a stale end found by a sync). A snapshot is a commit whose tree is the working tree at that moment, untracked files included and ignored files left out. It is built from a temporary index (`GIT_INDEX_FILE`): the real index is copied (so unchanged files are recognised by their stat data and not re-read; `read-tree HEAD` seeds it when there is no index), `git add -A` brings it to the working tree, `git write-tree` stores the tree, and `git commit-tree <tree> -p HEAD` wraps it (no parent in a repository without commits) with a fixed identity `Kiln <kiln@localhost>` passed through the environment, so no user git configuration is needed. The user's index, working tree, stash list, `HEAD` and branches are never touched.

Objects are kept alive by refs `refs/kiln/sessions/<session id>/start` and `.../end`, which do not appear in branch lists. The log records each snapshot (`snapshot_taken`, or `snapshot_failed`) so the index rebuilds them; the index only caches them. A Session diff is `git diff -M <start> <end>` between those two commits (tree to tree), with files and line counts from `--name-status` and `--numstat` and one file's patch on demand. A running Session's "so far" diff goes from its start snapshot to a live snapshot that no ref keeps. A whole-Ticket diff goes from the earliest start to the latest end among the Ticket's Sessions, per repository (one diff for each working tree root the Sessions ran in). Empty diffs are normal: a Session's result may be an answer.

Git runs through the `git` command line (`std::process`, with time limits, no `git2` or `gix`). Kiln starts a Session off the UI thread: the Ticket's worktree and the start snapshot are made on a background task, and the tab opens when they are done, before the agent exists. End snapshots are taken by whichever Kiln process (app or CLI) syncs first after the Session ends, which is within a poll or two while the app runs.

Optionally a Ticket gets its own worktree: Settings `worktrees_dir` (default `<repo parent>/<repo name>.worktrees`), chosen per Session start with "Use worktree": `git worktree add <dir>/<ticket id> -b kiln/<ticket id>` from the current `HEAD` of the main checkout, reused when it exists, and the Session's `cwd` is that worktree (the same sub-folder when the Workspace sits below the repository root). `kiln worktree list|remove <ticket> [--force]` manages them and refuses to remove one with uncommitted changes. Two running Sessions that share a working tree raise one Decision card per pair (`worktree`, `ignore`) and put a warning on both header chips; a linked worktree is a different working tree, so it never warns. Scratch Sessions count. Kiln never blocks or moves a running Session. The `worktree` option only records the intent, because the user restarts the Session with "Use worktree".

## Considered Options

- **`git stash create`** (the plan's first idea): omits untracked files, which agents create constantly, so new files would be missing from every diff. Rejected.
- **`git add -A` on the real index, then reset**: touches the user's index and races with their own git commands. Rejected for a temporary index.
- **Keep patches in Kiln's own store**: duplicates what git already stores and loses rename detection and cheap storage. Rejected; commits behind refs cost almost nothing.
- **A git library (`git2`, `gix`)**: a heavy dependency for a handful of plumbing commands, and `gix` lags on index edge cases. Rejected.
- **Move a running Session into a worktree**: needs the agent to change directory under its own feet. Rejected; the card tells the user to restart it.
- **Take the end snapshot from the agent's `SessionEnd` hook**: the hook must never block or fail the agent, and a terminal that dies sends no hook. Kiln takes it from the log instead.

## Consequences

- Sessions need a repository to have a diff. Outside git, `kiln diff` says "not a git repo"; Sessions that predate snapshots, or whose snapshot failed, say why.
- Snapshot refs are removed by `kiln git prune --older-than <days>`, and by the app at start for Sessions that ended more than twice Settings `done_retention_days` ago (default 60 days, never under 7). Git may then collect the objects; the log lines stay and a rebuild brings the rows back until the next prune.
- A big repository makes the start snapshot slower (stat the tree, hash new files); the Session still starts, just a moment later. The end snapshot is off the agent's path.
- The event log gains `snapshot_taken`, `snapshot_failed` and a `worktree` field on `session_started`; the index schema is version 5 (a `snapshots` table); Settings gain `worktrees_dir`. Details in `docs/FORMATS.md`.
- One diff per repository: a Ticket whose Sessions ran in the main checkout and in its worktree gets two entries (they are different working tree roots).
- A custom `worktrees_dir` is shared by all repositories; Ticket IDs are unique per Workspace, so two repositories used by one Workspace should not both be given the same Ticket's worktree under one folder.
