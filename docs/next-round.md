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
| No comments in code | Yes, for the user's applications. The card carries the explanation instead. |
| 22.2 Restore Sessions after a restart | Yes. |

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
- It grows out of the existing card panel; do not add a second kind of panel.
- **No comments in code**: a Setting makes the Primer tell agents not to write code comments and to explain on the card instead. Existing comments are not removed. Doc comments, licence headers and lines a tool needs (`// SAFETY:`, `#[allow]` reasons, lint directives) need a rule.

### 22.2 Restore Sessions after a restart

- Reopen terminals in their folders and layout, and resume Claude conversations with `claude --resume`.
- Needs an ADR first: [ADR-0010](adr/0010-sessions-are-numbered-terminals.md) removed layout restore, because a restored shell looks like the old work and is not. The new ADR must answer that.
- Kiln already records each Claude session ID, folder, number and Ticket.
- Work in flight when Kiln closed is still lost. Resuming a large conversation after its prompt cache expired re-reads all of it, which costs usage: show that before resuming.

## Open questions for the user

1. Restore: bring everything back automatically, or offer "Restore last Sessions" on launch? Suggested: offer it, because resuming can cost usage.
2. No comments: on for every Workspace by default, or switched on per Workspace? Do doc comments count?
3. Who writes the "why" on the live card: the agent as it works (uses tokens), or only Kiln's own facts until the Session ends?
4. Should a destructive command also play the permission sound?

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
