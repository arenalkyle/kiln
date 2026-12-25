# Ghost Sessions: agents without a terminal, directed by Kiln's code

_2026-12-23. Agreed with the user. Not built yet (Phases 57 to 59)._

The user wants to label a Ticket and later see its pull request, with next to no output on the way. A **Ghost Session** is an agent Session without a terminal, one `claude -p` process for each step, in its own git worktree.

This changes earlier decisions:

- [ADR-0010](0010-sessions-are-numbered-terminals.md) says a Session is a numbered terminal, and removed Kiln's worktrees. A Ghost Session has no terminal and no number until the user opens it, and Kiln makes worktrees again, for Ghosts only.
- The notes of the last round advised against agents that start agents, worktree management and automatic merging. The user wants them here.

Decisions:

- **Kiln's code directs, no model does.** It picks the Ticket, runs the checks, waits for CI, repoints and merges. In the user's transcripts an agent that directs re-reads its whole context at every step.
- **Fresh context for each job.** One run builds, another reviews. Fixing goes back to the builder's conversation.
- **Auto mode, never skipped permissions.** What auto mode refuses becomes a card.
- **A yes on a parent covers its tree.** It counts for every Ticket below whose ID continues the parent's, also those added later, and for the others that were below when the user said yes or that the user moved there. A Ticket an agent moves in asks first. A Ticket of another repository or folder is not covered. Switching a covered sub-Ticket off keeps Ghosts away from it and everything below it, until the user switches it on again; no `kiln` command of an agent lifts that. It is kept in local app data, not in the Ticket.
- **Waiting costs nothing.** A Ghost that needs an answer ends; the answer resumes it.
- **Merging** needs the repository's setting, passed checks on that commit and a clean review; for main branches also a sentence in the project's own rules, read from the base branch. Everything goes through a pull request.
- The usage record ([ADR-0018](0018-usage-records-in-the-workspace.md)) gets an optional `stages`: tokens per stage. Older versions ignore it.

## Considered Options

- **Hidden terminals**: rejected; the program's screen would have to be read to know what it does.
- **The user's `/dictator` skill**: rejected by the user; it is general, not Kiln's, and its director is a model.
- **The Agent SDK**: rejected; it needs Node or Python beside Kiln, and the command line gives the same stream.

## Consequences

- Kiln has to run for Ghosts to go on; without a window is enough ([ADR-0016](0016-closing-the-window-keeps-sessions.md)).
- It depends on the `gh` command and on Claude Code's stream format, which can change. What cannot be read becomes a card, not a guess.
- [ADR-0028](0028-ghosts-like-sessions.md): a step loads the user, project and local setting sources, committed hooks run, and a run that changes a hook or a `.claude` settings file records it. Once those files differ from where the branch started (for a stacked branch, where its unmerged chain started), later steps load the user source only.
- Known limit (ADR-0028): a hook runs outside auto mode's checks, so a Ghost could edit a script that a hook then runs.
