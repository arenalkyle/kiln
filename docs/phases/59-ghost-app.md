# Phase 59: Ghosts in the app

## 59.1 The Ghosts panel (builder)
- Files: new `crates/app/src/ghosts_panel.rs`, new `crates/app/src/ghosts_model.rs`, `crates/app/src/app.rs`, `crates/app/src/toolbar.rs`, new `crates/app/src/terminal_area/ghosts.rs`, `e2e/ghosts.rs` (new), `docs/UI.md`.
- A panel on the right (side from 50.1), 320 px, with a title bar button that shows how many run: "3 Ghosts working" in its tooltip. The button is there when Ghosts are on or one is running.
- A row per Ticket: ID and title, stage in words with an icon, repository, pull request number, time in the stage, tokens so far. Order: waiting for you, failed, working, pull requests open, queued with the reason ("blocked by TIX-3", "5h limit at 82%"), finished today.
- A press grows the row: the stages passed, each with time and tokens ("about"), a thin bar of their shares; its branch and base, and the stack in order; what it does now, from hook events; **Open**, **Stop**, **Pull request**.
- At the bottom: running and allowed, tokens today by Ghosts.
- `TerminalArea` owns the director; it runs in the background mode of Phase 32 too, and Ghosts count as work there, for keeping awake and for the question before quitting.
- Off with a hint when Ghosts are off: one sentence and a button to Settings.
- Tests: order; the reasons; growing keeps the scroll position; 30 rows; the window closed while Ghosts run.
- Decisions (59.1):
  - **Open** is not in the panel yet: it means taking over, which 59.2 builds.
  - The director runs on its own thread and the area takes in its snapshot twice a second. It starts when Ghosts are on, or at once when saved runs exist, and lets go of the lock when Ghosts are off and nothing runs.
  - Only running steps of this Kiln's director are work (kept running, awake, the quit question), held for 10 s across the gap between two steps.
  - A pull request this Kiln will merge once its checks pass (merge when green) also counts for the quit question and keeps Kiln running without a window, but does not keep the computer awake. One stopped or waiting for the user does not count.
  - A stopped or failed Ghost has a Start button. After a "stop all", starting one (also with `kiln ghost start <ticket>`) leaves every other run and queued Ticket stopped. An open pull request has Stop, which holds back the merge; in a shared pull request, stopping any of its Tickets does.
  - After a Workspace switch the old director ends in the background and a new one takes over. A run names its Workspace and only that one's director acts on it. Runs are still saved by Ticket ID, so a Ticket whose ID another Workspace's run has gets no Ghost until that run is gone.
  - "Today" is the UTC day, as in the usage totals. Times in the panel move in steps of 10 s.
  - The check commands of a Ghost run without a console window in the app.
  - The app starts and stops a Ghost with `TerminalArea::start_ghost` and `stop_ghost`.

## 59.2 Settings and taking over (builder)
- Files: `settings_view/sections/ghosts.rs`, `settings_view/preview.rs`, `crates/app/src/ghosts_panel.rs`, `crates/app/src/terminal_area/launch.rs`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
- **Section:** the switch, how many at once (1 to 8), the 5-hour limit, and a row per repository: folder and name; **Stop at the pull request** or **Merge when CI passes and the review is clean**; merge commit or squash; one pull request only; connectors it may use.
- Choosing to merge shows the sentence the project's `CLAUDE.md` needs, whether the base branch has it, and **Add it**, which edits the file in the user's checkout and leaves committing to them.
- **Open:** stops the running step after its present tool call and resumes the conversation in a pane, in its worktree, with a number like any Session. **Give back** in its menu, or closing it, lets the director go on from what is in the worktree. While it is open the director starts nothing for that Ticket.
- Turning Ghosts off lets running steps end and starts no more.
- By hand: a real Ticket from label to merged pull request in a test repository, and one taken over and given back.
- Tests: take over in each stage; give back with uncommitted work; the sentence found, missing, or only on another branch.
- Decisions:
  - Taken Tickets are kept in `ghosts-taken.json`; the app resumes the conversation only once the director has set `taken` on the run, so two processes never work in one worktree.
  - A step between two tool calls is stopped there; a running check command is stopped at once. Runs sharing the worktree or group are held too.
  - The hold names its Session; a restore and Continue fresh move it, and it is released only when no pane of it is left. Without a pane it waits while its Session is starting or waits to be restored.
  - Given back with uncommitted work, a fixing step commits it; a committed change is checked and reviewed again.
  - **Add it** writes `CLAUDE.md`, or an existing `AGENTS.md`, for the repository's default branch.
  - Repository rows are saved with the page's other fields; **Remove** takes effect on save.
