# Next round

_Written 2026-12-22. Planned work, not started. Nothing here is built. Add to it freely; the user will start it in a separate session._

**Start only when** the current round (Phase 20 in [PHASES.md](PHASES.md), branch `ci/feedback-2`) is on `main`. Branch from `main` then. The items below build on its Session bar, status bar and alerts.

**Goal, in one line:** run several Claude Code Sessions and know what actually happened: what changed, what was checked, and what needs you.

**Specified on 2026-12-23** as Phases 21 to 26 in [PHASES.md](PHASES.md#phases-21-to-26-the-next-round), which has the numbers used from now on. The items below keep their old numbers.

Parts 2 and 3 were specified the same day as [Phases 27 to 43](PHASES.md#phases-27-to-43-parts-2-and-3-of-the-next-round); where a note below differs, that text wins.

**Built**, apart from Phase 43. The round after it: [Phases 44 to 64](phases/README.md).

## Decided by the user (2026-12-22)

| Item | Decision |
| --- | --- |
| 21.1 Proof of checks | Yes. Status bar shows what was tested, plus a log of the runs. |
| 21.2 Warnings | Yes. Destructive commands at the top of the activity section and on cards; collision warnings too. |
| 22.1 Live Session card | Yes. Always updating, small button to open it at any time. |
| No comments in code | Yes, set per repository, not for all of Kiln. Turn it on for the Kiln repository. The card carries the explanation instead. |
| 22.2 Restore Sessions after a restart | Yes, with a "Restore last Sessions" button. Nothing comes back by itself. |
| Sound for destructive commands | No. |
| Doc comments (`///`, `//!`) | They stay. The rule is about ordinary comments. |
| Existing comments in Kiln's code | Clean them out, as its own task (22.3). |

Dropped: comments on diff lines, a "since you last reviewed" queue, a separate needs-you inbox (cards, sounds and the blinking alert cover it).

## Phase 21: Know what happened

### 21.1 Proof of checks

The user's words: "showing on the little taskbar thing basically what was tested and a log of the tests that were ran? like (745/745 pass (kiln/tests/*)".

- Detect test, build and lint runs in a Session from its hook events (command, output, exit).
- The status bar shows the focused Session's latest result with its scope, e.g. `745/745 pass (kiln/tests/*)`.
- A click opens a log of the runs: time, command, scope, result, duration.
- Files changed after the run: the result is marked out of date, not hidden.
- Show only counts the tool printed. With no readable count, show pass or fail alone. With no run, say "no test run seen", never "untested" or "false": a false warning costs trust.
- Recognising commands is a heuristic. Start with a small list (cargo test/nextest, npm/pnpm/yarn test, vitest, jest, pytest, go test, dotnet test) and let a Workspace add its own.
- Today Kiln registers `PreToolUse` and `PostToolUse` but not `PostToolUseFailure` (`crates/core/src/session/launch.rs`). A failed run probably needs it.

### 21.2 Warnings

- **Destructive commands**: pinned at the top of the activity section, marked, and shown on the Session's card. Candidates: `git reset --hard`, `git checkout --`, `git restore`, `git clean`, `git stash` (including `pop` and `drop`), forced push, branch deletion, `rm -rf` and its PowerShell equivalents, dropping database tables.
- **Collisions**: warn when a Session edits a file another live Session changed and has not committed, and when one runs destructive git in a checkout another Session uses. Name both Sessions.
- Advisory only. The hook never blocks (project rule), so a warning can arrive after the command ran. Word it that way.
- Edits made through shell commands are invisible to path tracking. Say so in the user guide.
- Related gap: in a shared checkout, a Session's diff can include another Session's edits. Marking files "also touched by Session N" would fix that.

## Phase 22: Live Session card and restore

### 22.1 Live Session card

- One card per Session. It updates while the Session works, and stays after it ends.
- Shows: what changed and why, the latest checks (21.1), warnings (21.2), and the exact command Claude is asking permission for.
- A small button opens it at any time (Session bar entry, status bar, or both).
- **No extra tokens.** The card never asks a model for anything while the Session works. It is built from what Claude has already written and Kiln already receives:
  - What was asked: the user's last prompt (`UserPromptSubmit` hook).
  - Why: the short text Claude writes between tool calls, read from the Session's transcript. Kiln already reads that file for usage and results (`crates/core/src/usage.rs`, `result.rs`).
  - Doing now: the current tool call; shell commands carry Claude's own one-line `description`.
  - Plan: Claude's own task list, when it keeps one (from its tool calls).
  - What changed: files and line counts from Kiln's git snapshots.
  - Checks and warnings: 21.1 and 21.2.
  - At the end: Claude's final message (`last_assistant_message` of the `Stop` hook), which replaces the running text.
  - Limits: the "why" is only as good as what Claude writes as it goes, and the transcript format is not a contract, so a missing part is left out. Text is shown as Claude wrote it, shortened, never reworded.
  - The existing `claude -p` summary (`summary_command`) does use tokens. It must not run for the live card.
- It grows out of the existing card panel; do not add a second kind of panel.
- **No comments in code**: a switch per repository, off by default and on for the Kiln repository. It makes the Primer tell agents not to write code comments and to explain on the card instead. Turning it on removes nothing by itself. Doc comments stay. Licence headers and lines a tool needs (`// SAFETY:`, `#[allow]` reasons, lint directives) need a rule.
  - Decide where the switch is stored (a file in the repository travels with it; Kiln's settings keep it private to this PC). A new file format needs an ADR.
  - A Session can touch several repositories: the rule follows the repository of the file being edited, so the Primer must name which repositories it covers.
  - The instruction adds a line or two to the Primer, the only token cost of this item.

### 22.2 Restore Sessions after a restart

- A "Restore last Sessions" button, offered on launch when there is something to restore. Nothing is restored without a click.
- It reopens terminals in their folders and layout, and resumes Claude conversations with `claude --resume`.
- Needs an ADR first: [ADR-0010](adr/0010-sessions-are-numbered-terminals.md) removed layout restore, because a restored shell looks like the old work and is not. The new ADR must answer that.
- Kiln already records each Claude session ID, folder, number and Ticket.
- Work in flight when Kiln closed is still lost. Resuming a large conversation after its prompt cache expired re-reads all of it, which costs usage: show that before resuming.

### 22.3 Clean the comments out of Kiln's code

- Its own task and its own commits, with no behaviour change mixed in. Do it when no other branch is open: it touches nearly every file and would conflict with all of them.
- Remove ordinary `//` and `/* */` comments in `crates/`. Keep doc comments, `// SAFETY:` notes, reasons on `#[allow]`, licence headers and anything a tool reads.
- Before removing a comment that records a reason someone could undo by mistake (an OS bug, a race, a format quirk), move the reason to a test name, a doc comment, an ADR or `docs/`. Do not lose it.
- Leave `vendor/` and `spike/` alone.
- One crate per commit; build, tests, clippy and fmt after each.
- Update the project `CLAUDE.md` so agents working on Kiln follow the rule from then on.

## Not decided, worth considering

- Usage per Session and Ticket: now asked for, see Part 2.
- Hand off: the agent writes a short note into the Working Doc and a new Session starts from it.

Advised against: mobile app or remote access, plugin marketplace, agents spawning agents, worktree management, auto-merge, auto-approval, automatic messages to keep the cache warm.

## Part 2: Usage per Ticket and search (asked by the user, 2026-12-22)

The items are decided. The details under them are proposals that nobody has checked yet: verify them against the code before building.

**Build order:** P2.1 and the live Session card (22.1) change the same card. Build the live card first, or do the two together.

### P2.1 Usage per Ticket

- Show the tokens used by each Ticket on its cards, the Ticket detail and the live Session card (22.1). A Ticket's total is the sum of its Sessions. Scratch Sessions show their own.
- No extra tokens: the counts come from the transcripts Kiln already reads (`crates/core/src/usage.rs`).
- Show token counts, with input, output, cache write and cache read apart. Do not show a share of the 5h or 7d limit per Ticket unless it can be measured; do not estimate it.
- Gap: the usage samples are kept for 7 days only (see [FORMATS.md](FORMATS.md)). A Ticket's total needs a lasting record, which must not live only in the index ([ADR-0002](adr/0002-markdown-tickets-with-derived-index.md)).
- To verify: how a resumed conversation, subagent transcripts and a Session rebound to another Ticket are counted, with nothing counted twice. Where the data is missing, say so rather than showing zero.

### P2.2 Search past Sessions

- One search box over past Sessions: prompts, Claude's replies, commands run, files touched, and the Ticket. A result opens the Session, with its Ticket and diff.
- Local only, no model calls. The search index is derived and rebuildable.
- A `kiln` command for it, with `--json`, so agents can look up earlier work.
- To verify: Claude Code deletes old transcripts after a while (`cleanupPeriodDays`), so decide whether Kiln keeps its own copy of the searchable text, and where. Transcripts can hold secrets, so a copy needs a stated retention and a way to clear it.
- To verify: whether SQLite full-text search (FTS5) is available in the current build, and the index size on a real history.

### P2.3 Keep the PC awake

- While a Session is working, stop the PC from sleeping. Let it sleep again when no Session is working, including one waiting on the user. All three platforms.

### P2.4 Paste a screenshot

- Pasting an image into a terminal saves it to a file and types the file's path, so Claude can read it.
- Decide where the files go and when they are deleted.

### P2.5 Keep agents running

- Closing Kiln no longer ends running work; opening it again reattaches to the live terminals.
- Decided in [ADR-0016](adr/0016-closing-the-window-keeps-sessions.md): the Kiln process stays without a window, and terminals do not move to another process. Restore ([ADR-0017](adr/0017-restore-last-sessions.md)) covers what did not survive, such as after a reboot.

## Part 3: Fixes and more features (asked by the user, 2026-12-22)

Decided by the user; notes marked "To verify" are not checked against the code. P3.4 (answer prompts from the card) was dropped; the numbers are not reused.

### Fixes

- **P3.1 Activity log goes away.** The log at the bottom right (commands run, files read and edited) must not stay on screen: it disappears by itself, and can still be opened. Where 21.2's destructive commands show instead is open. Proposal, not yet agreed: a red count in the status bar that opens the list, besides the cards.
- **P3.2 No desktop notifications while the user is on Kiln.** While a Kiln window has focus, send no desktop notification, whichever Session it is about. P3.3 covers that case. Today only the Session being looked at is skipped.
- **P3.3 Show who is waiting.** A Session waiting on the user is marked in the left sidebar, and also on its pane when that pane is showing.
- **P3.11 Copy and paste in the terminal must be exact.** Text copied from or pasted into a terminal sometimes comes out with wrong or messed-up letters. The user wants to select and copy just the part they need, so no "copy last reply" button. Phase 20.1 changes these keys: first check whether it still happens after 20.1. The user has also seen it in other terminals, such as Ghostty, so the cause may lie in the program running in the terminal (for example Claude Code's screen drawing) and not only in Kiln. To verify: cause not known, and whether Kiln can fix or work around it; try non-ASCII and wide characters, wrapped lines, multi-line and large pastes, and bracketed paste.

### Features

- **P3.5 Ticket timeline.** Prompts, edits, test runs and commits in order, across all of a Ticket's Sessions.
- **P3.6 WSL Sessions in the Windows app.** Linux terminals in the Windows window, with hooks and diffs working. To verify: paths, where the hook binary runs, and how it reaches the event log.
- **P3.7 Find in terminal.** Search the scrollback.
- **P3.8 Drag a file in.** Dropping a file on a terminal types its path.
- **P3.9 Terminal text size.** A control in Settings only.
- **P3.10 Mute button.** Mute and unmute sounds and notifications with one click. No scheduled quiet hours.
- **P3.12 Running processes.** Show the servers and watchers each Session left running, with their ports, and let the user stop them.
- **P3.13 Before and after screenshots.** Capture a page before and after a Session's UI change, side by side. To verify: which pages, and what takes the capture.
- **P3.14 Context meter.** How full each Session's context is.
- **P3.15 Usage warning.** Alert at 80% of the 5-hour limit. It follows P3.2 and P3.10.
- **P3.16 Session timer.** How long each Session has been working or waiting.
- **P3.17 Rendered Markdown in the file viewer.** `.md` files can be shown formatted, not only as raw text, with a way to switch to the raw text for editing. To verify: reuse the Working Doc viewer's Markdown rendering rather than add a second one.
- **P3.18 The file viewer is not a pop-up.** The user dislikes it opening as a pop-up inside the Claude view. It opens with a real X to close, not a back button; it stays open so the user can leave it and come back; and it can be moved into its own pane beside a terminal. To verify: which view does this today, and how it fits the File tabs (18.1) and pane dragging (15.1).
- **P3.19 Live reload.** An open file updates as it changes on disk. To verify: what happens with unsaved edits; never overwrite them without asking.
- **P3.20 Images and diagrams.** The file viewer shows images, and Mermaid diagrams inside Markdown. Mermaid may be much more work than the rest, and images should be simpler: do images first. To verify: how to draw Mermaid in GPUI; any new or heavy dependency needs a stated reason.
- **P3.21 Maximise a pane.** One shortcut fills the window with a pane, and again restores the split.
- **P3.22 Confirm before closing.** Ask first when closing a Session that is still working.
- **P3.23 Side-by-side diff.** A switch between one column and two.
- **Maybe, not decided: unpushed marker.** Flag repositories with uncommitted or unpushed work. Do not build yet.

## Part 4: Terminal, status bar, todo and card fixes (asked by the user, 2026-12-23)

The items are the user's, and the choices proposed under them were accepted by the user on 2026-12-23. "To verify" is not checked.

**Build order:** P4.1 (it makes Claude Sessions hard to use), then P4.2 to P4.4, then P4.5. Split into sub-phases, with the open points decided: [PHASES.md](PHASES.md), Part 4.

### P4.1 Scrollback of a Claude run (bug)

- Asked: the scrollbar of a Claude Session covers only that Session. Scrolling up must not show the shell line Kiln typed (`claude --settings ...claude-settings.json`). After Claude exits, the terminal and its scrollbar show only what the shell had: no leftover Claude screen.
- Cause: `claude_scrollback` is on by default and sets `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1` (`crates/core/src/settings.rs`), so Claude Code draws on the main screen. Its output and the typed command share one scrollback with the shell, and it stays there after exit. Plain shells never do this.
- Fix: the terminal service gives each Claude run its own screen and scrollback, and puts the shell's back when Claude exits. It must also cover `claude` typed by hand.
- Cheaper fallback: turn `claude_scrollback` off by default. Claude then uses the alternate screen, which fixes both, but Kiln has no real scrollbar over the conversation.
- To verify: how the start and exit of a run are detected (hook events are asynchronous and may arrive after the first output), resize, and `claude --resume`. Test with a real Claude Code.

### P4.2 Session bar

- Make the Claude and shell buttons smaller (keep the 28 px hit target).
- Sessions have no names, only their numbers. Drop the folder or title text on terminal entries; the folder stays in the tooltip. File, diff and document tabs keep their titles.

### P4.3 Status bar

- The percentages are hard to tell apart (which belongs to 5h, which to 7d). Box each limit with its label, meter, percentage and reset time.
- Order, in groups separated by `|`: `| usage limits | spend | input / output / efficiency |`, then whatever else the bar shows.
- Show input and output tokens, and an efficiency figure. Efficiency = cache-read tokens as a share of all input tokens (input + cache write + cache read), with that definition in the tooltip.
- Track usage per model, shown as separate fields. Today `crates/core/src/usage.rs` does not read the model from the transcripts. Per model, show tokens and cost; a per-model share of the 5h or 7d limit only if Claude Code reports it. The bar stays short: it names the models used today, and a click opens a popover with the full table per model and per Session.
- The working directory shows in one place only. Keep it in the terminal header (right for each pane of a split) and remove folder and branch from the status bar.
- This overlaps P2.1 (usage per Ticket) and P3.14 (context meter): build them on the same data.

### P4.4 Todo priorities

- The quick-add box gets a High / Medium / Low selector at its right side, so priority no longer needs `!high` typed.
- Rename Normal to Medium. Colours: High red, Medium orange, Low yellow (design tokens, checked in both themes, the label kept beside the colour).
- `## Normal` is a heading in `todo.md`, so this changes a Workspace file format: it needs an ADR, and `## Normal` must still be read ([FORMATS.md](FORMATS.md), "Todo list").
- Yellow and orange are close in a light theme: check the contrast.

### P4.5 Decision cards redesign

- Asked: how the cards are made and what they say must be improved. They must match [getinfinitary](https://getinfinitary.com/): its anatomy, wording rules and actions, drawn with Kiln's design tokens. Read its pages and look at its screenshots before building.
- Today: a card is a title, a Markdown body and options with a label each. Kiln writes them itself (drift, review findings, results); an agent cannot raise one, as `kiln cards` has no command for it (`crates/cli/src/cards.rs`).
- What Infinitary does ([docs](https://docs.getinfinitary.com/cards-and-decisions), [their repository](https://github.com/infinitary-labs/infinitary-apps)): the card leads with a one-sentence answer; a sentence holds one fact in at most 25 words; 2 or 3 actions with one recommended; options compared in rows by what each gives and gets; detail folded away; a line saying what a click does; free text, decline and "put aside" always there; "Chat" revises the card in place; urgent first, then oldest, and the card being read never moves. Only the user's part is asked: what the agent decided or already does is never a button. No undo was found.

How to get there:

- A `kiln decide` command with typed fields, so an agent can raise a card: question, one-sentence answer, 2 or 3 options (gives, gets), recommended option, optional evidence (files, diff, image), what happens on each answer. The command rejects text over the limits.
- The Primer says when to raise one (only when the user's choice changes what happens next) and how to write it.
- Card layout, top to bottom: Session number and Ticket; question as title; one sentence; option rows with the recommended one tagged; folded evidence; a text box; buttons with number keys.
- Answers: an option, "something else" in text, later, or decline. The answer is pasted into the Session through the existing delivery queue (`cards deliveries`), with its safety rules.
- Rewrite the drift and review finding cards to the same rules. Resolved cards stay readable with the answer given.
- Plain typed fields, not agent-written HTML.
- To verify: how this sits beside Claude Code's own question prompt, so one question is not asked twice. Put screenshots of the built cards in `docs/screenshots/` and ask the user to look at them (Kiln todo list).

## Research behind this (2026-12-22)

By a sub-agent; the evidence for 21.1 and 21.2 is mostly blog posts, so treat them as good bets.

- Usage limits: [claude-code#16157](https://github.com/anthropics/claude-code/issues/16157), [#38335](https://github.com/anthropics/claude-code/issues/38335).
- Losing track with parallel Sessions: [Hacker News](https://news.ycombinator.com/item?id=47573483).
- "Tests pass" without a current run: [one person's audit](https://wpnews.pro/news/i-checked-101-tests-pass-claims-from-my-ai-coding-agents-35-weren-t-true).
- Sessions overwriting each other: [two agents, one line](https://dev.to/joshinamsterdamai/we-let-two-claude-code-agents-change-the-same-line-at-once-34nh), [a git stash gotcha](https://dfadler.com/blog/when-two-ai-agents-edit-the-same-file-a-git-stash-gotcha).
- Claude Code: [hooks](https://code.claude.com/docs/en/hooks), [statusline](https://code.claude.com/docs/en/statusline), [prompt caching](https://code.claude.com/docs/en/prompt-caching).
- Herdr already has [session restore](https://herdr.dev/docs/session-state/), a [usage bar mod](https://herdr.dev/mods/berkeatac/herdr-usage-bar/) and a [diff review plugin](https://github.com/persiyanov/herdr-reviewr). Do not claim those as differences. No todo plugin or durable task record was found, but its plugin index was not checked.

## Added later

_Other agents: add new items here with the date and who asked._
