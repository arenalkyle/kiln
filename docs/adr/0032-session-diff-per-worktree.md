# ADR-0032: The diff sidebar shows the worktrees a Session edited in

Status: accepted (2026-12-28). Amends ADR-0005.

## Context

The diff sidebar shows the repositories of all open terminals. ADR-0005 defines a Session's diff as two snapshots of one checkout, which leaves out worktrees the agent moved to and work that an earlier Session left behind.

## Decision

- The sidebar shows, for the focused Session, each worktree in which its Claude wrote edits, and no other.
- An edit is a call of an edit tool, or a change to git's state by a command. Kiln looks for the second when a turn ends and when the diff is opened, not after each command. Paths that another Session's edit tools wrote do not count.
- For each worktree it shows the uncommitted work and the commits that the base branch does not have, whoever made them.
- The set is derived from the event log. Snapshots and `kiln diff` stay as ADR-0005 has them.

## Considered options

- **Track single files per Session**: rejected; the owner wants the state of the worktree, with work from closed Sessions.
- **Compare git's state around every command**: rejected; more often than needed.

## Consequences

- Two Sessions that edit one worktree both show it.
- A command run in one worktree that writes into another is missed.
- Commits disappear from the diff once the base branch has them.
