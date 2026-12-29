# ADR-0032: The diff sidebar shows the worktrees a Session edited in

Status: accepted (2026-12-28). Amends ADR-0005.

## Context

The diff sidebar shows the repositories of all open terminals. ADR-0005 defines a Session's diff as two snapshots of one checkout, which leaves out worktrees the agent moved to and work that an earlier Session left behind.

## Decision

- The sidebar shows, for the focused Session, each worktree in which its Claude wrote edits, and no other.
- An edit is a call of an edit tool, or a change to git's state by a command. Kiln looks for the second when a turn ends and when the diff is opened, not after each command, and only in worktrees where the Session ran a command in that turn. Such a worktree counts if, between the turn's first command there and then, its HEAD reflog got an entry, or a file git reports as changed or untracked has a modification time in that window (a deleted file: its nearest existing folder). Nothing is recorded before a command and the hook runs no git. A turn cut off, also by quitting Kiln, is looked at up to its last event. Paths that another Session's edit tools wrote do not count.
- For each worktree it shows the uncommitted work and the commits that the base branch does not have, whoever made them.
- The set is derived from the event log. Snapshots and `kiln diff` stay as ADR-0005 has them.

## Considered options

- **Track single files per Session**: rejected; the owner wants the state of the worktree, with work from closed Sessions.
- **Compare git's state around every command**: rejected; more often than needed.

## Consequences

- Two Sessions that edit one worktree both show it.
- A command run in one worktree that writes into another is missed.
- A file moved in with an old date is missed, and so is a change that leaves the tree clean without moving HEAD.
- What the user changes in that window counts too, as does another Session's commit or command there.
- A change to the index only, such as staging a file written before the window, is missed.
- What a background command writes after its turn ended is missed.
- A clock set back during a turn shrinks or empties the window, and changes are missed.
- Only the newest 100 HEAD reflog entries are read.
- `git -C <dir>`, `cd ~/x` and `cd $VAR` are not followed to their folder.
- An old deletion counts when anything else gives its folder a new time in the window, such as build output. It does not count when another Session's edit tool wrote in that folder then, also if this Session's command deleted the file.
- It also still counts when another Session's write creates a new subfolder in that folder during the turn, which can list an unchanged worktree.
- An edit or a command on a Windows network path (`\\server\share\...`) is not listed.
- Commits disappear from the diff once the base branch has them.
