# Phase 58: Ghosts, the director

Kiln's code decides what happens next. No model does, so waiting, choosing and merging cost no tokens.

## 58.1 Queue and stages (builder)
- Files: new `crates/core/src/ghost/queue.rs`, `ghost/stage.rs`, `ghost/director.rs`, `crates/core/src/events.rs`, new `crates/cli/src/ghost.rs`, `docs/FORMATS.md`, `docs/CLI.md`.
- **What may start:** `agent-ready` and allowed by the user, Ready (nothing blocks it), with a known repository, not already running. By priority, then age. A parent stands for its sub-Tickets, and its yes covers them ([ADR-0021](../adr/0021-ghost-sessions.md)); a Ticket without any is one unit.
- **When:** Ghosts are on, fewer than `max_running` run, and the account is under `stop_at_percent` of its 5-hour limit. An unknown limit starts only one. Running Ghosts are not stopped at the limit; no new step starts.
- **Stages:** Investigating, Implementing, Testing, Reviewing, Fixing, PR open, Merged; and Waiting for you, Failed.
  - The director sets those it knows: Testing (it runs the repository's own check commands itself), Reviewing (a new run with a fresh context), PR open, Merged.
  - The agent reports the change from Investigating to Implementing with `kiln stage`.
- **One Ticket's way:** build, checks, review, and on problems fixing in the builder's conversation with only the failures as its prompt, at most 3 times; then the pull request. The reviewer answers in the findings format of Phase 9.
- **Tokens per stage:** what the transcript used between two stage changes. Marked "about", since parallel sub-agents overlap. Kept in the usage record as an optional `stages` ([ADR-0021](../adr/0021-ghost-sessions.md)).
- State is written to local app data after every change, so a restart goes on where it was. A run whose process is gone is resumed once, then becomes a card.
- `kiln ghost list|start|stop|log`, all with `--json`.
- The director is a plain state machine: `next(state, facts) -> Vec<Action>`, pure, with the doing apart.
- Tests: every change of stage; limits; two Ghosts in one repository; restart in each stage; a blocker added while running; property test: no sequence of facts gives two runs for one Ticket.

From 57.2, to do in 58.1:
- Check `is_agent_ready` again before every resume or fix step.
- Kill running Ghosts when Kiln quits.
- Raise a card when `run_step` returns `Err`.
- A first step that failed before Claude ran (unreadable `settings.json`, round limit) left no conversation: its card's `yes` starts anew instead of resuming.

Left over from the 57.2 review, to do in 58.1:
- Nested `.claude` folders are neither compared nor denied: refuse uncommitted ones.
- `SKILL.md` should say the space in "@ types" is Kiln's.
- `${VAR}` MCP commands are refused falsely; a relative `PYTHONPATH` or `bash -lc` gets through.
- `*_PAT`, `*_PASS`, `*_PWD` and cookie variables still reach the settings file.
- An unknown MCP server name ends with no card.
- A base branch whose `.claude` changed makes later steps load the user's settings source only ([ADR-0028](../adr/0028-ghosts-like-sessions.md)).
- Changed by [ADR-0028](../adr/0028-ghosts-like-sessions.md): a repository with committed Claude hooks gets Ghost runs, and the director records in `hook_change` what a run changed of hooks and `.claude` settings files. Known limit: a hook runs outside auto mode's checks, so a Ghost could edit a script a hook runs.

Decisions (58.1):
- The director is hosted by whoever makes a `Director`: `kiln ghost start` now, the app in 59.1.
- A yes on a parent covers its sub-Tickets (changed later, [ADR-0021](../adr/0021-ghost-sessions.md)), and a parent with sub-Tickets is never a unit of work itself.
- Check commands are `[[repos]]` `checks`, split into words and run without a shell, 30 minutes each; the fixing step gets the last 4,000 characters of the one that failed.
- Every review finding, of any severity, goes to fixing.
- The 5-hour limit is known for the first account only; for another, one Claude step at a time.
- A run whose review is clean rests until 58.2 opens its pull request.
- A card's answer counts when all the run's cards are answered.
- Git-ignored `node_modules`, `.venv`, `vendor` and `target` folders are not searched for `.claude` folders.
- A review that ends with `done` and no findings raises a card.
- Check commands keep the console (no hidden window), so that Ctrl-C reaches them on Windows; 59.1 decides what the app does.
- `kiln ghost stop` with a Ticket that has no run fails.

## 58.2 Pull requests and merging (builder)
- Files: new `crates/core/src/ghost/pr.rs`, `ghost/merge.rs`, `crates/core/src/pr_card.rs`, `docs/USER_GUIDE.md`.
- **One pull request per repository** and Ticket tree. Sub-Tickets in other repositories get their own there.
- **Stacks:** a sub-Ticket that depends on another of the same repository branches from it, and its pull request names that branch as its base, in the field and in the body's first line. Independent ones branch from the default branch. With `one_pr`, all sub-Tickets of a repository are commits on one branch, one after another.
- Kiln pushes and opens the pull request with the title and body the agent gave. Never a push to `main`, `master`, `development` or `develop`, never a force-push there.
- **CI:** Kiln asks `gh` every 60 s, slower after 10 minutes. On a failure the Fixing step gets the failing job's name and its trimmed log (55.1's rules).
- **Merging**, only when all hold:
  1. the repository's setting is **Merge when CI passes and the review is clean**;
  2. every check passed on this very commit, and there is at least one;
  3. the review has no open finding;
  4. GitHub says it can be merged;
  5. for `main`, `master`, `development` and `develop`: the project's own rules allow it. Kiln looks for this exact sentence in `CLAUDE.md` or `AGENTS.md` on the **base branch**: `Kiln Ghosts may merge pull requests into <branch> when CI passes and the review is clean.`
  - Otherwise a PR card is raised (53.2) and the user decides. Pressing Merge there is the user's approval.
- **Stacks merge from the bottom.** After one is merged Kiln repoints the next to the branch below it, waits for its checks to pass again, and goes on. Method `merge` by default. With `squash`, Kiln first rebases the next one onto the new base; a conflict goes to Fixing.
- After merging: the Ticket is closed with the pull request's address, the worktree removed, the remote branch deleted only if nothing is stacked on it.
- Check first: GitHub's own stacked pull requests and what it does to a base branch that is deleted, so that Kiln does not work against it.
- Tests: with a fake `gh` and real local repositories: a stack of three, the middle one failing, a conflict after squash, a merge refused, a head that moved, the sentence only on the Ghost's branch, no checks at all.
- Done when: on a test repository a stack of two merges by itself with the setting and the sentence, and stops at cards without either.

Check first (from GitHub's documentation and `gh` 2.97.0; nothing tried on a real repository):
- A pull request based on another's branch is not a GitHub stack unless it is linked (`gh stack link`, "Create stack"). Kiln never links them. A linked stack is merged and rebased by GitHub itself; the lease on every push keeps Kiln from overwriting that, and a moved head gets a card.
- When a merged pull request's branch is deleted, GitHub points open pull requests based on it at that one's base. Kiln repoints them itself before it deletes, and deletes only when none is based on the branch, so it does not depend on that.

Decisions (58.2):
- One pull request per sub-Ticket, stacked where one depends on another; `one_pr` gives one per repository and tree.
- A sub-Ticket starts on a sibling's branch once that one's pull request is open. Sub-Tickets sharing a branch are worked one at a time.
- After the one below is merged the base is merged into the next branch, or with `squash` the branch is rebased; the review holds when that needs no one's hand.
- For 5 minutes after a push, checks without a failure are not taken as complete, and a head GitHub has not caught up on is waited out. A skipped check is not a passed one.
- The default branch is fetched before a new Ghost branch is made; if that fails, the run does not start.
- On a shared branch, each review covers everything since the branch started.
- Upper pull requests of a stack get their card only once they are at the bottom.
- Only GitHub Actions jobs have logs; others are named only.
