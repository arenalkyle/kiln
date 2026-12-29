# UI overhaul: decisions

Decided by the user in a grilling session on 2026-12-21. Phases: [PHASES.md](PHASES.md) 14 to 19. Not started. Where this disagrees with [PLAN.md](PLAN.md), the glossary or an ADR, this is newer: 14.1 records it in a new ADR and updates them.

Visual target and motion rules: [UI.md](UI.md). Light and dark follow the OS.

## Sessions

- A Session is any numbered terminal, running Claude or a shell. A Ticket is an optional link.
- A narrow far-left bar holds two buttons: **Claude** (opens a shell and types `claude`) and **Shell**. No prompts, no Ticket input, no "Use worktree".
- Numbers 1, 2, 3... count up and are not reused until Kiln restarts. One number is one terminal: clicking it focuses it, or puts it in the current pane if hidden. Closing the terminal removes the number.
- A new Session starts in the focused terminal's folder, else the Workspace root. Right-click a button: "Choose folder…".
- Kiln's worktree feature is removed (checkbox, core code, `kiln worktree`, shared-checkout card). A worktree the user's agent makes shows like any other repo path.

## Panes and launch

- No Detach button. Drag to a pane edge to split (grids included), to the middle to tab, dividers to resize, outside the window for a new window, and back to re-dock.
- Named layouts and layout restore are removed. Terminals and split arrangement are never restored after a full quit.
- Launch: last Workspace, no terminals, just the two buttons. Remembered: window size, which sidebars are open and their widths, open ticket and file tabs.
- Header above each terminal, small: Session number, folder, branch. Ticket chip and Working Doc only when Tickets are on.

## Tickets

- Off by default, switched in Settings. Off hides the sidebar, Ticket chips and Ticket cards.
- On: collapsible sidebar beside the Session bar, grouped Todo, In Progress, Done. Ready and Blocked are badges inside Todo. These are display names; ticket files keep their states.

## Diff sidebar

- Collapsible, on the right. Shows the worktrees in which the focused Session's Claude edited ([ADR-0032](adr/0032-session-diff-per-worktree.md)); shells do not count.
- One group per repo, files separated by path, untracked files included. Nothing outside a git repo appears.
- Per repo selector: **Uncommitted**, **All** (default: every listed commit plus uncommitted), or single commits (click, shift-click a range).
- Commit list: branch commits not on the base. Base is the open PR's base (via `gh`), else the default branch. No PR review comments.
- No "only since this Session started" filter. Label a repo "shared" when another Session was active in it.
- `+N −N` on every row. Clicking a file unfolds its changes in place (panel widens), with open-as-tab.
- **Review** button (second agent, findings become Decision cards) shows only when a reviewer is selected in Settings.

## Files

- Any file (diff row, Working Doc, path in a terminal) opens in a Kiln tab: syntax colour, save, markdown preview, "Open in external editor".
- Ctrl+P quick-open for the current folder. No file tree, not an IDE.

## Status bar, cards, activity

- Bar keeps Needs you, decisions, info, Tickets awaiting, usage.
- A chip grows one card panel out of itself, filtered to that chip, in the artifact's card style. Catch-up ("Since you last looked") is a view in it; its separate panel goes. Nothing pops up by itself; new items pulse their chip.
- A card's Session number focuses that terminal.
- Script cards and the Browser panel stay, invisible until they have content.
- Usage: show what Claude Code reports (5h and 7d percentages, or spend-limit percentage), else tokens and estimated cost for today and 7 days, marked as an estimate. Works for Pro, Max, Team and Enterprise with no plan setting.
- Activity has no section: a small bottom-right feed for the focused Session that fades when idle and expands on click.

## Logo

[assets/logo/kiln.svg](../assets/logo/kiln.svg): a flat off-white kiln arch on a muted clay tile, used at every size. The user asked on 2026-12-22 for a more muted and simpler mark; it replaces the one picked on 2026-12-21. `assets/icons/generate.mjs` makes the Windows, macOS and Linux icons from it.

## To verify before building on it

- Reading a shell's current folder on Windows, macOS and Linux (17.1).
- Percentages reach only a statusline script, only for Pro, Max and gateway spend limits, per current docs; none found for Enterprise seats (19.2). The script must keep the user's own statusline working. A `claude` typed by hand may report none.

## Decided while building (2026-12-22)

The user delegated these to the agents.

- **Claude button (14.2)**: types the agent command, with Kiln's hook wiring, into a shell; the Session ends when the agent process goes, and accepted findings are pasted only while it is seen running. A Ticket's Start Session still spawns the agent directly. A `claude` typed by hand is not tracked.
- **Diff sidebar (17.2)**: replaces the diff panel; its activity list, Attach result and Session/Ticket lists are gone from the UI (result cards and the CLI still cover them). Unfolded files stop at 500 rows.
- **Session bar as the tab list (user feedback, 2026-12-22)**: the pane tab strip and the terminal header are gone; where this log or the plan above says tab, tab bar or header, read the Session bar (tabs) and the status bar (folder, branch, Working Doc). A drop on a pane's outer quarter splits on every side; the order of tabs is no longer arranged by hand. A hidden entry clicked comes into the current pane, as numbers did. The Browser button is on the Session's entry.
- **Dragging (15.1)**: the outer quarter of a pane's body splits on that side, the rest and the tab bar add a tab; a drop on a tab goes before it. The Split, Detach and Move to buttons are gone; the split, detach and re-dock keys stay. A keyboard split starts in the focused terminal's folder, like a new shell. Session numbers drag like tabs (and focus on release, not press). A tab alone in its detached window, released on the desktop, takes the window there: GPUI 0.3.0 cannot move a window, so it is reopened at that place with the same size. Wayland does not tell window positions and GPUI only drags files between windows there, so a tab released outside opens a new window, a lone one stays, and none can be dragged back.
- **Browser button**: shown only while the Session's browser has a real page (not blank or new-tab), followed over a second DevTools connection. The last one closing also closes the panel.
- **File tabs (18.1)**: gpui-component's `syntect` feature for colour; files over 2 MB are not opened; mixed line endings are kept as they are.
- **Tickets off (16.1)**: the `tickets_enabled` setting. Off also leaves Tickets out of the Catch-up brief, shows a Ticket or External ticket Session as Scratch, and drops the Ticket text from a Scratch Primer. A Ticket card is a card naming a Ticket, except review cards, which stay with the ID removed. Ticket shortcuts do nothing; Working Doc tabs already open are left open. In Todo, ready Tickets sort before blocked ones; the detail view's state button also reads Todo.
- **Quick-open (18.2)**: `Ctrl+P` wins over shell history at a prompt (pressing it again sends it on), but stays with programs on the alternate screen or reading the mouse; `Ctrl+Shift+P` always opens it. It lists with `git ls-files` or a bounded walk (20,000 files), no new dependency.
- **Opening paths (18.2)**: `Ctrl`/`Cmd`+click on an existing file only; relative paths are tried in the shell's current folder, then its start folder (not the repository root). HTML Working Docs still open in the viewer only.
- **Launch and restore (15.2)**: an empty window says how to start and takes the keyboard. The window's size, display and maximised state are remembered (not full screen) and kept inside a connected display. With Tickets off, Working Doc tabs are not reopened but stay remembered. Splitting an empty pane just starts a shell in it.
- **Usage (19.2)**: Kiln's `statusLine` wrapper (`kiln-hook statusline`) records what Claude Code reports and then runs the user's own statusline, so theirs looks as before. The chip shows the reported percentages (any of 5h, 7d, spend, until they reset); otherwise tokens for today and 7 days with Claude Code's own cost estimate, marked `est.`. Kiln keeps no price table. Percentages are account-wide, taken from the newest Session that reported them.
- **Activity feed (19.2)**: one per window, for its focused terminal's Session: the last 3 steps, up to 30 when clicked; it fades after 8 s without a new step and is solid again under the pointer. Paths are relative to the Session's folder.
- **Terminal header (15.2)**: replaces the row of header chips; a chip's state dot, Ticket and Working Doc moved into the header, and its repository and worktree names are left to the folder. The Ticket button opens the Ticket (an External ticket: its stub, plus **Open link**). Deep folders keep their first and last two names. Folder and branch are read every 1.5 s off the UI thread.
- **Title bar (16.2)**: Kiln draws its own on every window, in place of the native one and the header row (the main one carries Catch up, Diff, Tickets, Settings). Linux compositors that draw their own keep it, above ours.
- **Terminals (16.2)**: dark in light and dark mode alike, as in the illustration, with a fixed ANSI palette; the pane tab bar, header chips and sidebars follow the theme.
- **Type (16.2)**: IBM Plex Sans and JetBrains Mono are built into the app (`assets/fonts`, OFL), so all platforms match; the terminal uses JetBrains Mono instead of Consolas, Menlo or DejaVu.
- **Icons (16.2)**: generated once by `assets/icons/generate.mjs` and committed. macOS gets a margin around the logo; Linux's window class is `kiln`.
- **Status bar and card panel (19.1)**: chips are Needs you, decisions, info, Tickets awaiting, then usage; running Sessions have no chip (the Session bar shows them). Tickets awaiting are Tickets whose Session waits for you (a prompt, or its turn is over) or that have an open Decision card; none while Tickets are off. A chip pulses when it gets something it did not hold before, not for what is there at launch. The panel sits above its chip; the **Catch up** button opens the same panel under itself on "Since you last looked". It closes on Esc or a second click on what opened it, not on a click elsewhere. The empty "Cards" button row is gone. The Browser button shows only while the Session's browser has a real page open (not blank, new tab or devtools).
