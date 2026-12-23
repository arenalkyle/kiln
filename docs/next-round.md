# Next round

_Written 2026-12-22. Planned work, not started. Nothing here is built. Add to it freely; the user will start it in a separate session._

**Start only when** the current round (Phase 20 in [PHASES.md](PHASES.md), branch `ci/feedback-2`) is on `main`. Branch from `main` then. The items below build on its Session bar, status bar and alerts.

**Goal, in one line:** run several Claude Code Sessions and know what actually happened: what changed, what was checked, and what needs you.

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

- Usage per Session and Ticket: which one used the limit. Usage limits are the best-evidenced complaint found.
- Hand off: the agent writes a short note into the Working Doc and a new Session starts from it.

Advised against: mobile app or remote access, plugin marketplace, agents spawning agents, worktree management, auto-merge, auto-approval, automatic messages to keep the cache warm.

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
