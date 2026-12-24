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

## 59.2 Settings and taking over (builder)
- Files: `settings_view/sections/ghosts.rs`, `settings_view/preview.rs`, `crates/app/src/ghosts_panel.rs`, `crates/app/src/terminal_area/launch.rs`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`.
- **Section:** the switch, how many at once (1 to 8), the 5-hour limit, and a row per repository: folder and name; **Stop at the pull request** or **Merge when CI passes and the review is clean**; merge commit or squash; one pull request only; connectors it may use.
- Choosing to merge shows the sentence the project's `CLAUDE.md` needs, whether the base branch has it, and **Add it**, which edits the file in the user's checkout and leaves committing to them.
- **Open:** stops the running step after its present tool call and resumes the conversation in a pane, in its worktree, with a number like any Session. **Give back** in its menu, or closing it, lets the director go on from what is in the worktree. While it is open the director starts nothing for that Ticket.
- Turning Ghosts off lets running steps end and starts no more.
- By hand: a real Ticket from label to merged pull request in a test repository, and one taken over and given back.
- Tests: take over in each stage; give back with uncommitted work; the sentence found, missing, or only on another branch.
