# Kiln user guide

Terms are defined in [GLOSSARY.md](../GLOSSARY.md). The installers and requirements are in the [README](../README.md).

## Workspace and Tickets

A Workspace is a folder of markdown files: `tickets/`, `external/`, `scripts/`, `conventions/`, `brain/` and `.kiln/`. The files are the truth; Kiln's index can be rebuilt from them.

Tickets are **off** by default. Switch on **Show Tickets** in Settings to get the Ticket sidebar, Ticket chips and cards, and Working Docs. While it is off they are hidden; nothing is deleted, and the `kiln` command and hook work as usual.

The sidebar, beside the Session bar, lists Tickets as **Todo**, **In Progress** and **Done**; click a heading to collapse it. A Todo Ticket is badged **Ready** or **Blocked**. The sidebar creates, filters, edits and closes Tickets. A Ticket has at most one Working Doc, opened with **Working Doc** (or **Create Working Doc**); HTML docs open in their own window, and **Open as file** beside the button shows the source. **Open in editor** uses your system's default application.

A parent Ticket with sub-Tickets or acceptance criteria (task lines under an "Acceptance criteria" heading) is a **Plan**, and its sub-Tickets are its Phases. A Session on it, or on one of its sub-Tickets (a Phase), shows a marker above its terminal, such as "Phase 3 of 8 · 2 of 5"; a click opens the **Plan** panel with every Phase and its criteria. Click a criterion there or in the Ticket view to tick it, or let the agent run `kiln ac <ID> <n>`.

## Title bar

**Search**, **Diff**, **Tickets** (when on), **Todo**, **Ghosts**, a bell and the Settings gear sit at the top right. A lit button means its panel is showing. In a narrow window they are icons only.

Drag a button to move it; Esc while dragging puts it back. **Settings, Layout, Top bar** moves the buttons by keyboard and hides any but Settings. The Ghosts button is there whether Ghosts are on or off; while one works it shows their number and a small pulsing dot (still with reduced motion).

Right-click a button, or a figure or button of the status bar at the bottom (or focus it and press the menu key or Shift+F10), to hide it, change its settings or bring hidden ones back. Right-clicking the empty bar lists everything on it with a check mark. The Settings button and the card button cannot be hidden.

Drag the divider between two panels to resize them, or focus it and use Left and Right; widths are remembered.

The bell mutes Kiln: no sound and no desktop notification until you press it again, also after a restart. The marks in the Session bar, cards and warnings stay.

## Todo

**Todo** opens your own quick list; the button shows how many items are open. It is kept in `todo.md` in the Workspace (`docs/FORMATS.md`), so you can edit it anywhere, and it is separate from Tickets.

- Type in the line at the top and press Enter; it stays ready for the next one. **H**, **M** and **L** beside the line set the priority (Medium at first, kept until the panel closes); Up and Down in the line change it. Ending a line with `!high`, `!medium` or `!low` wins for that line.
- The order is the priority, in three groups: High, Medium, Low. Drag an item onto another to take its place (and its priority), onto a group's name for the top of that group, or onto the gap below a group for its end.
- From the list (click an item, or press Esc in the input): Up and Down select, Alt+Up and Alt+Down move, Space ticks, Enter or a double click edits, Delete removes, Ctrl+Z (macOS Cmd+Z) undoes a removal, Esc closes.
- Ticked items collect under **Done**, with **Clear done**. Deleting and clearing offer **Undo**.
- On an item: **Send to Claude** types it into the focused Claude terminal without sending it (not at a permission prompt or question); **Make Ticket** (Tickets on) creates a Ticket from it and leaves the item.

## Sessions and terminals

- The bar at the far left has two icon buttons side by side: **Claude** (spark) and **Shell** (prompt). Shell opens a plain shell: PowerShell (else `cmd`) on Windows, your login shell elsewhere. Claude opens one and types the agent command into it (a Scratch Session); the shell stays when the agent exits.
- A click starts at once in the focused terminal's current folder and account. With no terminal in front, it starts in the folder and account used last, else the Workspace folder.
- Right-click a button (or press the menu key or Shift+F10, or hold it) for the start box; the button's tooltip says so. `Ctrl+Shift+K` (macOS `Cmd+Shift+K`) in a terminal opens it for Claude and starts nothing. It lists your pinned folders, then the 8 latest; the pin keeps a folder or lets it go, and **Browse…** takes another. Type to filter, move with Up and Down, and press Enter or **Start**. A folder that is gone is struck through.
- With more than one [Claude account](#settings), the box also has the accounts, beside the folders (below them in a narrow window), set to the one last used in that folder or the nearest folder above it. An account that is not signed in says so, with **Sign in**. A Session's entry then has its account's colour on its left edge and its name in the tooltip. A shell started in a further account uses that account for a `claude` you type in it.
- **Shift+Enter** puts a new line in Claude Code's prompt. In a plain shell it is an ordinary Enter.
- **Move the cursor by clicking:** `Ctrl+click` (macOS `Cmd+click`) a character in Claude Code's prompt and the cursor goes there, also in the prompt pinned while you scroll up. On the path of an existing file it opens the file, as anywhere. Kiln sends arrow keys, and does nothing where they might miss: outside the typed text, on a row with a pasted-text or image placeholder or with joined characters (flags, skin tones, combined emoji), to another row while an `@` menu may be open, past 2,000 keys, with Claude's full-screen renderer (the click goes to Claude), and when Claude draws its own cursor instead of the terminal's.
- **Line keys**, in Claude and in shells: `Alt+Left` and `Alt+Right` (macOS `Cmd+Left`, `Cmd+Right`) go to the start and end of the line; `Ctrl+Left` and `Ctrl+Right` (macOS `Option+Left`, `Option+Right`) move by word. A full-screen program that is not Claude, such as Vim, gets these keys as they are. In Claude's prompt, `Cmd+Backspace` on macOS and `Ctrl+Shift+Backspace` elsewhere delete to the start of the line.
- **Dictation and IMEs** work in terminals (`Win+H`, the macOS dictation key, Japanese or Chinese input). Unfinished text is underlined at the cursor and reaches the program once you commit it. Text with a line break arrives as a paste, so nothing runs by itself.
- **Copy and paste** work as usual (see Keys). A selection can reach into the scrollback: drag past the top or bottom, turn the wheel while dragging, or `Shift`+click. A paste of several lines arrives as one paste and does not submit to Claude. Pasted text reaches the program exactly, except control characters other than tab and line breaks, which are removed: a stray escape would read as a key. A large paste goes in while you keep working, and what you type after it arrives after it. A picture on the clipboard without text, such as a screenshot, is saved in Kiln's local app data and its file path is pasted, quoted for Claude Code or the shell, without Enter; this works in any terminal. When there is text too, the text is pasted. **Files** are pasted the same way when copied in the file manager, or dropped on a terminal from Explorer, Finder or a Linux file manager: each path is quoted for the program there, with a space between and after, and no Enter. The terminal under the pointer takes the drop and its pane shows an accent border while a file is over it; a file dropped on a file, diff or document pane does nothing. A path that cannot be typed (a line break in its name) is left out with a notice. Saved pictures are deleted after 7 days, when Kiln starts; one over 32 MB is refused with a notice. Copy gives exactly the text you selected. When a program writes over that text or the width changes, the highlight goes but the text is kept: a small "Selection kept" note says so, and `Ctrl+C` (macOS `Cmd+C`) still copies it, once. Typing, pasting or clicking lets it go. Scrolling does not change a selection. A line the terminal wrapped is copied as one line. Lines that Claude Code or another program breaks itself are copied as separate lines: Kiln does not join them, because a guess would damage code. In a full-screen program the selection covers only its screen. A program that uses `Ctrl+V` itself on Windows or Linux (Vim's visual block) needs its other key (`Ctrl+Q`).
- **Find** in a terminal: `Ctrl+Shift+F` (macOS `Cmd+F`; `Ctrl+F` stays with the program) opens a small bar at the top right. It searches the scrollback and the screen for plain text, wrapped lines included; capitals count only when you type one. It starts at the newest match: `Enter` or the up arrow goes to older ones, `Shift+Enter` or down to newer, round at the ends. The count reads from the oldest ("3 of 17"); past 1,000 matches only the newest 1,000 are kept. A full-screen program keeps its own history, so there only the screen is searched and the bar says "this screen only". `Esc` closes the bar and leaves the view where you are.
- Kiln starts Claude Code with its classic renderer (`CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1`), so the conversation is in the terminal's scrollback and has a real scrollbar. While Claude runs, the scrollback and scrollbar hold only that run; the shell and its history come back when Claude exits (or while an external editor or `Ctrl+Z` has it paused). After `Ctrl+Z` and `fg` the run's scrollback starts empty. Turn this off under **Claude scrollback** in Settings; it applies to terminals opened afterwards. A `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN` or `CLAUDE_CODE_NO_FLICKER` variable you set yourself is left alone; while the Setting is on it wins over Claude Code's saved `/tui` choice.
- **Claude's prompt area** (the prompt box with what is under it, or a question or permission prompt) sits on the bottom edge of the pane, on a new Session too; the conversation starts at the top.
- **Full output with folding** (under **Claude** in Settings, off by default; applies to Sessions started afterwards, with **Claude scrollback** on): Claude Code prints everything, and Kiln folds long commands, output, agent messages and thinking to a few rows and "… +37 lines". Answers, edits and dialogs are never folded. A click opens only that part in place and a second click folds it. A part taller than the pane gets its own box: it scrolls with the wheel, and you can drag its lower edge. Selection, links, copy and Find work across folded parts. A part Kiln cannot tell the end of is shown in full.
- A full-screen program that reads the mouse keeps its own history. Its scrollbar is relative: the thumb rests in the middle, dragging it turns the wheel, and it springs back. A press above or below it moves a few notches.
- Scrolled up in a terminal, a round **Jump to bottom** button shows at the bottom right, above Claude's pinned prompt when there is one. A dot on it says that new output arrived. Click it to go to the bottom; the terminal keeps the keyboard and your selection stays. In a shell, typing goes to the bottom; in Claude, only `Enter` that submits and `Esc` on an empty prompt do. Full-screen programs keep their own history, so the button does not show there.
- One quiet line above each terminal shows its folder and git branch (hover for the full path). With Tickets on, the status bar has a Ticket Session's Ticket and **Working Doc** (or **Create Working Doc**) buttons.
- Under the buttons is the only list of tabs, for every window: terminals by number, then File, diff and document tabs. The bar is narrow: a terminal's entry shows its icon and number, the others their icon, and hovering tells the rest. Terminals sit under the name of their folder. A waiting Session, a warning or an idle one shows as a mark beside the number, in a place of its own. The focused tab has the accent border, a tab in front of another pane is outlined, and a hidden one is bare. Click an entry to focus it, or to bring it into the current pane when it is hidden. Right click an entry, or press the menu key or `Shift+F10` on it, for **Session card**, **Browser** and **Close**. Close it there or with a middle click; a file with unsaved changes asks first, and so does a terminal that still works (see below). **Browser** is offered while the Session's agent has a browser page open. A new terminal takes the lowest free number. `Ctrl+1` to `Ctrl+9` (macOS `Cmd+1` to `Cmd+9`), from a terminal or the bar, goes to the Session with that number, in whichever pane, tab or window it is. On Windows with a layout whose top row needs `Shift` for digits (AZERTY), press `Ctrl+Shift` with the digit. `Ctrl+Shift+J` (macOS `Cmd+Shift+J`) puts the keyboard on the bar's entry for the tab in front; `Tab` moves on through the bar and `Esc` on an entry goes back.
- With Tickets on, **Start Session** on a Ticket runs the agent in a new terminal.
- Drag an entry of the bar to arrange terminals and files. Drop it on the edge of a pane to split (again for a grid), or in the middle to show it in that pane. Drag the dividers to resize. Drag an entry outside the window for a new window, and back onto a Kiln window to re-dock it; closing that window also re-docks its tabs. A tab alone in its window, dropped on the desktop, takes the window there. On Linux with Wayland a tab cannot be dragged back into another window, and a lone window is not moved by its tab (move it by its title bar): close the window or use the re-dock key to bring its tabs back.
- Ctrl+Shift+M (Cmd+Shift+M) lets the focused pane fill the window's terminal area; press it again, or the button at the pane's top right, to get the split back as it was. The hidden terminals keep running. Focusing one of them (from the Session bar, a shortcut, a notification or a card), splitting, dropping a tab or closing the pane also ends it. In a markdown file the key switches Formatted and Raw instead.
- One Kiln runs per data folder: starting it again brings the open window to the front.
- Closing a terminal where Claude is working, or whose shell still runs a command, asks first in a line above its pane: **Keep it open** (Enter, Esc) or **Close** (Tab, then Enter). An idle Claude, an empty shell, or a shell where you have not yet pressed Enter (whatever its startup files run) closes at once. Quitting Kiln with such work running asks the same way. The question goes by itself when the work ends, and nothing is closed. If the system ends Kiln, it cannot ask.
- Closing the main window while Claude is open in a terminal, idle too, or a shell still runs a command keeps Kiln running without a window: every terminal goes on, and detached windows close with it. A notification says how many Sessions keep running (none while muted or with notifications off). Start Kiln again to get the window back, with the same windows, splits, numbers and scrollback; a click on a Kiln notification does it too, and on macOS the Dock icon. Once nothing runs any more, Kiln saves and quits. With nothing running, closing quits at once. Unsaved edits are asked about first. If Kiln could not set up the channel a second start uses, closing quits as **Quit** does (not on macOS).
- **Quit** ends every terminal, and asks first as above: `Cmd+Q` on macOS; elsewhere **Quit Kiln** at the bottom of Settings, or `Ctrl+Shift+Alt+Q`. A crash, a restart of the computer, logging out and an update end the terminals too.
- Kiln starts in the last Workspace with no terminals: start one with **Claude** or **Shell**. The window's size and place, which sidebars were open and their widths, and your open document, diff and File tabs return (Working Doc tabs only with Tickets on; tabs whose file is gone are skipped). Terminals and splits do not.
Kiln passes Claude Code its hooks with `--settings` for each Session; your own Claude configuration is not edited. Its statusline setting goes through Kiln too, to read the usage Claude Code reports; your own statusline command still runs and looks as before. When a Session seems to work on a different Ticket, a Decision card asks you.

### Restore last Sessions

When you start Kiln after a run that had terminals, a line above the panes offers to bring them back. Nothing starts until you press **Restore last Sessions**.

- Claude conversations come back with `claude --resume`, in the same folder and with the same Ticket, as new Sessions. The line says about how many tokens the next message in each re-reads and whether the prompt cache has expired.
- Shells are new shells in the same folder. Their output, history and running programs are not kept, and no command is run again.
- **Choose…** lists every terminal with a check box. One that cannot come back says why: the folder or transcript is gone, it is already open, or the agent is not Claude.
- Windows and splits come back when the main window has no terminal yet; else everything opens as tabs.
- What could not be restored stays on offer. If what the line said has changed by the time you click (for example the cache expired), nothing starts and you are asked to look again.
- Closing the line drops the offer for good.
- If Claude Code asks how to resume, answer it yourself. Kiln sends a resumed conversation nothing (answers, findings, pastes) until your first message in it.

## Notifications

Kiln shows a desktop notification when a Claude Session needs you while you are in another program (while any Kiln window has the keyboard none is sent, about any Session, and none is sent later): a permission prompt, a question, an error, a new Decision card, or a finished turn. It names the Session's number and folder, never your prompt or files. Each change is reported once. Settings has two switches: all notifications, and finished turns. The bell in the title bar mutes these and the sounds at once.

- This works for `claude` you type into a shell too, from Claude Code 2.1.295: it asks the terminal whether it reads status reports (OSC 7501) and Kiln answers. An older Claude Code notifies from a Session started with Kiln (through its hooks). Typed by hand, it notifies only if it rings the bell: set `"preferredNotifChannel": "terminal_bell"` in `~/.claude/settings.json`.
- Claude Code inside tmux or over SSH may not get its status to Kiln.
- **Sounds.** Kiln chimes when Claude needs permission or an answer, also while you are in Kiln, and once per prompt. An optional softer one marks a finished turn (off by default). Settings has a main switch, one per sound and a **Play** button for each. Linux plays them with `pw-play`, `paplay` or `aplay`, whichever is installed. Before Claude Code 2.1.295 the permission sound can be several seconds late, as it waits for Claude Code's own notification.
- **Idle alert.** A Claude Session with no message for 50 minutes (Settings; 0 turns it off) shows a quiet clock in the Session bar, and you get a notification and a sound, once. After `/clear` the new, empty conversation is not alerted, and shows no time and no context %, until you send a message. A working Session and a plain shell never alert. It stops at the next message or when Claude exits. The notification says when Claude's prompt cache expires, if the Session reported it. A `claude` typed into a shell counts what you type as a message.
- **Who is waiting.** A Claude Session that needs permission, has a question or has a decision for you shows a blue hand on its Session bar entry, and a blue border and tag over its terminal. They go once you answer. With hooks only (a Claude Code that reports no status itself), a permission mark stays until the approved tool finishes. A finished turn is not marked.
- **5-hour limit.** When Claude Code reports 80% or more of the 5-hour limit used, Kiln says so once, with the time until it resets: in a pop-up (kept in the inbox) while you are in Kiln, else as a desktop notification (in a pop-up too if those are off or Kiln is muted). It warns again in the next window. With more than one account each is counted on its own and the warning names it. A click on the notification brings Kiln forward, opening its window again if you closed it. No sound of its own.
- Clicking the notification shows that Session on Windows and Linux. On macOS it brings Kiln forward only.
- Windows shows them only for the installed app (the installer registers Kiln as their sender); a build run from the source tree shows none unless an installed Kiln is present. Check Windows notification settings and Focus assist if none appear. Linux needs a notification service (every common desktop has one).

## Cards, diffs, review

- The status bar along the bottom of the window has one card button (inbox icon), always there. When something waits, the most urgent item's text stands beside the icon: needs you, then decisions, info cards, cards put aside and Tickets awaiting you. A press opens the card panel on that item's view (every card when nothing waits); a second press closes it. "Needs you" means a permission prompt, a question or an open decision; a finished turn does not count. Drag the bar's top edge to size its text (11 to 18 px); a double-click on the edge puts it back to 12.
- For the focused Claude Session the status bar also says how its last test run went (without one, its last build or lint), and how many files changed since. It only says "pass" when Kiln saw the result; a run it could not read says "result not seen". "no test run seen" means the Session changed a file and Kiln saw no run. Click it for every run Kiln saw; Esc closes the list. `kiln session checks <id>` prints the same.
- On the right it shows usage in groups: the 5-hour and 7-day limits, each in a box with a meter and the time until reset (amber from 75%, red from 90%); the spend limit, today's estimated cost and the focused Claude Session's cost; today's tokens in and out and the share of input read from the cache (`cached`); the focused Claude Session's model; then its context used, the time left on its prompt cache, and lines added and removed. Only what Claude Code reports is shown. With more than one account, the limits, spend, cost and tokens are those of the focused Session's account, named in front with its colour; a shell or file leaves the last one standing. The usage table has a part per account. In a narrow window the least important parts drop.
- Click the tokens or the model for the usage table: tokens and estimated cost by repository and by Ticket (today and 7 days, over all accounts), then by model for today, the 5-hour window and 7 days, with the cache efficiency. It has no rows per Session. Esc or a click outside closes it.
- A decision card has a header (Ticket, Session, age) and the question, then boxes: **Answer** (a one-sentence answer), **Options** (one numbered row each, the recommended one tagged "default"; the chosen row shows what it gives up and gets) and **Evidence**, which folds out in place: files, the diff and an image. The header's **Wider** button, or `W`, grows the card as far as the window allows. Urgent cards come first, then the oldest, and the list does not move while you are on a card.
- To answer, choose a row (click, `1` to `3`, or Up and Down) and send it with the button that names it (or Enter). On a card an agent raised you can type a note that goes with the choice, send **Something else** instead, or **Decline**; Ctrl+Enter (Cmd+Enter) sends from the text box. **Later** (`L`) puts the card aside under **Put aside**, out of the status bar's count, until you **Bring back** it. The answer reaches the agent when its Session is idle; until then the card offers **Send now** or **Cancel send**.
- **Diff** opens a sidebar with one group per git worktree the focused Session's Claude edited in. Pick **Uncommitted**, **All** (default: the branch's commits plus uncommitted changes) or single commits (click; shift-click for a range). Files are grouped by folder; a folder folds. The commits are those not on the base: the open pull request's base when `gh` can tell, else the default branch. A file unfolds in place, or opens in a tab. A long line stays inside the panel: move it sideways (wheel, trackpad, Shift+wheel, or Left and Right with the panel focused), or press **Wrap** in the header to show every line whole. **shared** marks a worktree more than one Session worked in.
- A file's diff in a tab shows in **One column** or **Two columns** (removed lines left, added ones right); the choice holds for every diff tab. Under 700 px the tab shows one column. Press a line to select it, drag or Shift+press for more, on one side at a time; Ctrl+C (Cmd+C) copies them and a double press opens the file at that line. A sideways wheel or Shift+wheel moves both columns.
- With a Reviewer CLI (Codex or Copilot) chosen in Settings, **Review** on a repository reviews the selected range and raises a Decision card per finding. **Accept** queues a finding and Kiln pastes it into the Session's agent only when that is safe.
- With **Cards for finished Sessions** on (the default; a Ticket's own off still wins), a finished Session leaves a result card, and an agent can hand in its result itself with `kiln result` ([CLI.md](CLI.md)), which shows also with the setting off. The card has a headline and only the boxes it has something for: Pictures, Changed, Numbers, Notes, Parts, Cost and Checks; with none, it shows the agent's last message. Its buttons are **Got it** (also Enter), **Open diff** when files changed, **Attach to Working Doc**, **Save as page** (one self-contained HTML file) and **Show Session** while the Session is live or ended within 24 hours. **Wider**, or `W`, grows the card. A press on a picture grows it, and a second opens it over the whole window, where a before and after pair has a divider to drag. Esc goes back one step at a time.

### Proposals and mock-ups

An agent can propose a Skill, a hook or a Script (`kiln propose`). The card shows everything saving would write. Read it to the end (the wheel, or the arrow and page keys with the card focused) and the save buttons come on. **This project** saves under the repository's `.claude/` (not committed); **All projects** under your Claude config folder. Kiln never writes over a file: with a taken name the card asks for another. **Undo** on the saved card takes back what it added, while the files are unchanged. **No** keeps the same proposal from coming back.

A hook's command runs by itself in later Sessions, so read it before saving.

An agent can also attach an HTML mock-up to a Decision card. **Open mock-up** in the card's evidence shows it in its own window, without network access. It reads only the files in its own folder; links and junctions there are not followed. On macOS its scripts do not run (until a test on a Mac shows a safe way), so it draws only what its HTML and CSS draw; a `preconnect` or `dns-prefetch` tag in the page can probably still reach a server there (it cannot send file contents; untested on a Mac).

## Left running

When something a Session started is still running, such as a dev server, the status bar says `1 running` (after 10 seconds; the shell, the agent and what the agent runs for itself are not counted). Click it for the list: the Session's number, the command, its folder, how long it has run, and its ports, which open in your browser. **Stop** ends that process and everything under it at once, without asking: politely first, hard 3 seconds later. A process that outlived its terminal is marked "terminal closed" and listed first. Kiln only remembers these while it runs: after a restart it knows only about open terminals.

## Session cards

A Session card says what a Claude Session is doing without opening its terminal: what you asked, what it wrote and is doing, its plan, the files it changed, its checks, and the permission it waits for. Open it with **Session card** in the menu of the Session bar entry, or **Show Session** on a result card; a second press closes it. The **Sessions** tab lists every agent Session, running and ended in the last 24 hours. An open card shows at the right of its header how long the Session has been working, waiting or done, and how full its context is, with a meter; a closed card shows the time. Hovering a Claude entry of the Session bar shows both too. A permission is shown to be read: answer it in the terminal (**Go to terminal**). Claude typed by hand into a shell has no card. `kiln session card <id>` prints the same.

**Pages**: with the [Session browser](#session-browser-off-by-default) on, Kiln takes a picture of each page the Session opens. Once a page has one from before a file edit and one from after it, the card shows both as **Before** and **After**; click them to grow them. A page first seen after the change shows only its latest picture. The pictures stay on this computer, outside the Workspace, and are removed at the age of the git snapshots.

### Usage per Ticket

A quiet line such as `1.2M tokens · 3 Sessions` shows in a Ticket's detail, on an open Session card (the Session's own, then its Ticket's) and above the cards while "Only TIX-1" is on. Click it for input, output, cache write and cache read, then the same per model. `not recorded` means Kiln does not know, not that nothing was used. `kiln usage --ticket TIX-1` prints the same numbers.

### Retro

Switched on under **Settings, Retro** (off by default), Kiln looks back at ended Sessions that were large enough: Claude Haiku scores each, says what the usage went on and names what could be saved. It runs in the background, one Session at a time, and waits while the 5-hour limit is over 80%. **Retro** on an ended Session's card reads one now, however small and also with the switch off; cards are raised only while it is on. The **Retro** tab of the card panel shows the Sessions read, by project and time, with difficulty beside cost, the patterns on their way to a card ("seen 2 of 3 times") and what was saved because of one.

Only what repeats becomes a card: by default 3 times, in 2 Sessions, within 30 days, at most three new cards a day.

**Also read Claude Sessions run outside Kiln** (off by default) covers the Claude folders of all your accounts, for conversations started from the day you switch it on, once one has been quiet for 30 minutes. Kiln only reads those folders. Such a record lacks the permission prompts, and says so.

Nothing of a retro leaves this computer, apart from the text Haiku reads.

### The Kit: agents Kiln brings

A Claude Session that Kiln starts has four small agents: `kiln:finder` (search), `kiln:runner` (commands), `kiln:builder` and `kiln:reviewer`. Nothing is installed in your Claude setup, and Claude outside Kiln does not change. If you or the project already have an agent with one of these names, yours is used. The models come from `[models]` in the settings file (`search`, `run`, `build`, `review`); the two search and command agents run at low effort.

**Settings, Claude, Agents** lists whose finder, runner, builder and reviewer a Session uses.

To change an agent, put your copy in `.kiln/kit/agents/<name>.md` in the Workspace. It replaces Kiln's file, its model too. The copies Kiln wrote last are in the `kit` folder of Kiln's local data. When an update changes a file you copied, a card shows both.

### Long command output

When a `Bash` or `PowerShell` command in a Claude Session prints more than 8,000 characters, Claude reads a shorter version. Reading a file or searching keeps the first part; anything else keeps the start, the lines that look like errors or failures, and the end. Every gap is marked, and the mark names a file with the whole output, which Claude can read. **Settings > Tokens** turns it off (**Trim long output**) or sets the size (**Trimmed length**). A change applies to Sessions started afterwards.

A command that fails (exits with an error) is not shortened: Claude Code does not allow it.

The saved files are in the `output` folder of Kiln's local data, with the same permissions as the event log. They may hold secrets (whatever a command printed). They are removed after 7 days, or sooner when they pass 500 MB.

### Continue fresh

A long conversation is read again with every message. When a Claude Session is idle and its context is over 200,000 tokens, or over 100,000 with its prompt cache expired, **Continue fresh** appears beside the context meter in the status bar and on the Session's card. The `x` next to it closes it for that Session and that reason.

It starts a new Session beside the old one, with the same folder, account, model and Ticket. Kiln puts a message in its prompt and does not send it, so you can add to it: the Ticket and Working Doc, the last three things you asked, Claude's last message, its open tasks, changed files, the latest check and open cards, each with where the rest is. The old Session stays as it is, marked "Continued in Session 4".

The limit, a limit per model and the model per kind of job are under **Settings > Tokens**.

## Ticket timeline

**Timeline** in the Ticket detail unfolds what happened on the Ticket over all its Sessions, newest first, by day (UTC): Sessions started and ended, your prompts, edits, test, build and lint runs, commits, and decisions asked and answered. It needs Tickets to be on; `kiln timeline <ticket>` shows the same without them.

Press a line to go there: a decision opens its card, edits unfold into their files (the name opens the file, **Diff** that Session's diff of it), and every other line opens the Session's terminal, or its Session card once the terminal is gone. It is read again every 5 seconds while open. While your pointer is over it or you have scrolled past its heading, new lines wait behind **Show n new**, so that what you read does not move. It starts with 50 lines; **Show older** adds more.

## Search past Sessions

**Search** in the title bar, or `Ctrl+Shift+S` (`Cmd+Shift+S`), opens a box over the terminals. Type words from a prompt, a reply, a command or a file name; results come as you type, one per Session, with its Ticket, date and the matching words in bold. Up and Down choose, Esc closes. Enter goes to the terminal of a running Session, and opens the Session card of an ended one, however old, with its changed files and their diffs (Tab, then Enter). "Still reading older Sessions" shows while the index catches up. For filters use `kiln search`.

## Activity log

The Activity button (history icon) in the status bar opens the focused Claude Session's latest steps, up to 30. It closes by itself 8 seconds after the last step or after the pointer leaves it, and on Esc, a second press or a switch to another terminal.

## Warnings

Kiln points out two things: a command that destroys work (`git reset --hard`, a recursive removal, `DROP TABLE` and the like), and two Sessions that have not ended touching the same files or checkout. They are advice only: Kiln never blocks a command, plays no sound and sends no notification.

- A new warning is unseen in the inbox and counted on the card button. The focused Session's also pops up at the bottom right (three, then "+n") and leaves after 5 seconds. "Seen", or "Mark all seen" in the card panel's Inbox tab, clears it. The step stays marked in the activity log.
- A Session with unseen warnings has an amber triangle on its Session bar entry, so it shows without opening the Session.
- The diff sidebar says "also Session 2" beside a changed file that another Session edited too.
- "⋯" on a warning, in its pop-up or in the inbox, is **Don't show this again**. For a command, Kiln offers a pattern such as `git checkout *`, which you can change: `*` stands for any words, and one part of a chained command is matched, so the others still warn. A line break shows as `␊`. A deletion that gets its targets through a pipe, as in `ls build | xargs rm -rf`, is the exception: the pattern offered is the whole command, and only that same command is hidden. A hidden command raises no warning, also in a shared checkout; its step stays marked in the activity log. The two-Sessions-on-one-file warning is hidden as a whole. Settings, **Notifications and sound**, lists what is hidden; remove a line to be warned about new ones again.
- What you have not seen is still in the inbox after a restart, without popping up again. Kiln's own errors and limits are kept there too.

Limits: a warning can come after the command has run; edits made by shell commands are not seen; git aliases and scripts are not looked into.

## Files

A file (a path in a terminal or a card, quick-open, "Open file" on a diff, a read file in the diff panel) opens in a File tab beside your terminals, never over one: further files join it as tabs in the same pane. A new pane takes the right half of the focused one, or the lower half in a narrow window. The `x` at the right of the file's header closes it. A File tab has syntax colour, line numbers, Ctrl+S (Cmd+S on macOS) to save. A markdown file opens **Formatted**; the switch in its header shows the **Raw** text (Ctrl+Shift+M, Cmd+Shift+M on macOS, switches too; it starts in Raw when opened at a line). Files over 256 KB are shown raw only. A file that changes on disk is read again once it holds still, keeping the view, the scroll position and the cursor, so a file an agent is writing can be read beside its terminal. A dot marks unsaved changes, and closing the tab or quitting asks first; an edit in place in a Working Doc does the same. If the system ends Kiln instead (macOS Dock Quit, logout, shutdown), it cannot ask: the unsaved text is copied to the `recovery` folder in Kiln's local app data, and the file itself is left as it was. A killed or crashed Kiln keeps no copy. Line endings, the BOM and the trailing newline are kept. If the file changed on disk, Kiln asks before overwriting. Binary, non-UTF-8 and files over 2 MB are not edited here; "Open in external editor" uses the command in Settings, else the system's default application.

**Images.** PNG, JPEG, GIF (first frame), WebP, BMP and SVG files open as a picture, with format and size in the header. It is fitted to the pane; a click shows it at full size, scrolled when larger, and another click fits it again. Transparent parts show a checked ground. An SVG also has **Raw**, to edit its text; an SVG that links to another file is not shown. A picture that changes on disk is shown again. Over 50 MB or 100 megapixels Kiln says so instead; use "Open in external editor".

In formatted markdown (File tabs, Working Docs, Ticket details) an image alone in its paragraph is shown when its path is relative and names a file in the document's repository or Workspace (else in its folder), at most as wide as the text. Other images stay links: one within a line, a missing file, an absolute path, a symbolic link, or one on the web. Kiln loads no image from the network.

**Diagrams.** A `mermaid` code block in a File tab's formatted markdown or in a Working Doc stays code, with a **Show diagram** button. It opens the diagram in its own window, light or dark as Kiln is, drawn by a copy of Mermaid built into Kiln, so it works offline. The page loads nothing from the network and its links do nothing. A diagram Mermaid cannot read shows Mermaid's message. The window keeps the diagram as it was when opened; press the button again after a change.

Other ways to open a file:

- **In a terminal**, hold `Ctrl` (macOS `Cmd`) over a path: it is underlined when the file exists, and a click opens it, at its line for `path:line:column` and `path(line,column)`. Relative paths are read from the folder the shell is in, then from the root of its repository. A program that reads the mouse gets the click everywhere else.
- **In a Working Doc**, "Open as file" shows its source; links to files (also in a File tab's formatted markdown) open in File tabs, relative to the document.
- **Quick-open**, `Ctrl+P` (macOS `Cmd+P`): type to filter the files of the focused terminal's folder, `Up`/`Down` to choose, `Enter` to open, `Esc` to close. In a repository, ignored files are left out; elsewhere `.git`, `node_modules`, `target` and the like are. Very large folders are listed in part, and the panel says so.

On Windows and Linux, `Ctrl+P` stays with full-screen programs (an editor, a pager, anything that reads the mouse): use `Ctrl+Shift+P` there. At a shell prompt, press `Ctrl+P` twice to send it to the shell.

## Scripts

When a Session ends, Kiln looks for long or repeated commands and multi-step lookups in its log and raises at most 3 Script cards per Workspace. A card shows the whole command; **Save Script** appears once it is drawn, and **Dismiss** stops Kiln asking. Nothing is saved without that approval. Commands that look like they hold a secret get no card, but the check is a heuristic: read before you save.

A saved Script is `scripts/<name>.md` in the Workspace. **Kiln never runs it.** Agents learn of Scripts from the generated `.claude/skills/kiln-scripts` skill (Sessions started in the Workspace) and from the Session's Primer. Once you edit that skill file, Kiln stops rewriting it.

From a terminal: `kiln scripts candidates`, and `kiln cards resolve <card> save` (asks to confirm, interactive terminals only).

## Session browser (off by default)

Set `playwright_mcp_command` in `settings.toml`, for example:

```toml
playwright_mcp_command = "npx @playwright/mcp@latest"
```

Each Claude Code Session then gets its own headless Chrome, Edge or Chromium (installed already; `KILN_CHROME` names another), which the agent drives through Playwright MCP. The profile is temporary, so it has none of your logins. Once the agent has a page open (not a blank or new-tab page), **Browser** in the menu of its Session bar entry shows it beside the terminal; when the last such page closes, the button and panel go. It is view only until **Take over**; keys reach the page only while the panel has focus; **Release** hands it back. If no headless browser starts, the browser gets a window of its own and Kiln says so. It closes when the Session's terminal exits.

The browser's debug port is on your machine only but has no password: another program on the machine could drive that browser.

## Phone

Off until you switch it on under **Settings > Phone** and save. It needs [Tailscale](https://tailscale.com) on the PC and on the phone, signed in to your own network, with MagicDNS and HTTPS certificates on.

1. Kiln then listens on `127.0.0.1` only and shows the command that makes it reachable on your network: `tailscale serve --bg --https=443 http://127.0.0.1:<port>`. **Run it** runs exactly that; you can also copy it and run it yourself, then press **Check again**. A `tailscale serve` setting you already have is never overwritten: Kiln takes port 8443 or 10000 instead. Kiln never uses Funnel. While Funnel is on for anything that leads to Kiln's port (any serve port, a TCP forward included), Kiln refuses every request, ends a code that is showing and says how to turn it off. It asks Tailscale about this once a minute and on **Check again**.
2. **Pair a phone** shows a QR code. It works once, for 5 minutes, and 10 wrong codes end it. Scan it, give the phone a name and press **Pair**. You can also open the address shown and type the code.
3. **Unpair** ends a phone's access at once. Unpair a lost phone.

Switching Phone off stops the server and, when Kiln's entry is all there is on its `tailscale serve` port, removes it (`tailscale serve --https=443 off`). Otherwise Settings shows the command to remove it, so that no other program can be reached through it. Paired phones stay listed and can be unpaired while Phone is off. If Kiln's port is taken by another program, free it and press **Try again**.

The phone's cookie belongs to the computer's Tailscale name, not to one port: the phone's browser also sends it to anything else you serve under that name (8443, 10000). Serve only programs you trust there, or unpair.

The paired phone shows a web app; add it to the home screen. A bar at the bottom switches its four views:

- **Needs you:** cards (urgent first) and the Sessions that wait; cards you put aside are folded below. Answer a card with its buttons or your own note, press **Later** to put it aside, **Bring back** to undo that. Merging a pull request asks for a second press. A Session's permission prompt or question is shown only: answer it on the PC. There is no "always allow".
- **Ghosts:** each Ghost, with **Stop** or **Start**, or **Allow…** for one that is not yet allowed.
- **Todo:** add a todo, or tick one.
- **Usage:** each account's limits.

While the phone is not connected, the last state is greyed with its time and nothing can be sent; nothing is queued to send later.

**Notifications.** Press **Turn on notifications** in the phone's app (on an iPhone only in the app added to the home screen). The phone is then told once of each new decision, permission, question, failed Ghost and pull request that is ready to merge; a press opens it. The text names only the kind and the Ticket's ID, such as "TIX-4 has a decision for you". None is sent while you are on Kiln at the computer (a Kiln window has the keyboard and you used the keyboard or mouse in it within 2 minutes), while Kiln is muted, or for a kind switched off under **Settings > Phone**; what was held back is not sent later. Kiln must be running. The phone takes back the notification of something that no longer waits when the next notification arrives or you open the app. To stop them on one phone, use the phone's notification settings, or unpair it.

A message goes encrypted through the push service of the phone's browser (Apple, Google or Mozilla), which Kiln reaches over `https`; this is the only thing Kiln sends outside your network for Phone.

**Keep the computer awake while something waits** (on by default) stops the computer from sleeping by itself while a phone is paired, Phone is on and a decision, permission prompt or question waits; a card you put aside does not count. It ends 12 hours after you last did something: used the keyboard or mouse in a Kiln window, moved into or out of one, or sent something from the phone. The screen may still turn off.
## Claude accounts

**Settings > Accounts** lists your own login first, then every further account, with its email, plan and whether it is signed in. Sessions of different accounts run side by side; they share skills, agents, commands, plugins, rules, settings and MCP servers, and keep login, conversations and limits apart. What you do in this section applies at once, not on Save.

- **Add account:** the browser opens and the row says "Waiting for the browser", with **Cancel**. After you sign in, the row shows the email, which is the name until you change it. Pick one of eight colours. Closing Settings while it waits cancels it.
- **Sign in again** for an expired login.
- **Remove** asks first. It removes the login and that account's conversations on this PC, not the account itself, and is off while one of its Sessions runs.
- **Your own login** can be removed too: Kiln first says what is lost and offers **Remove account** (signs it out, also for `claude` outside Kiln; its folder stays) or **Only remove from Kiln**. **+ Add account** then asks **Main account** or **New account**. While it is removed, the first further account serves new Sessions.

## Ghost settings and taking over

**Settings, Ghosts** has the switch, how many Ghosts work at once (1 to 8), the share of the 5-hour limit past which none starts, and one block per repository: its folder and name, **Stop at the pull request** or **Merge when CI passes and the review is clean**, merge commit or squash, one pull request only, and the connectors (MCP servers) a Ghost may use there. Choosing to merge shows the sentence the project's `CLAUDE.md` needs and whether the base branch has it. **Add it** writes the line into your checkout; committing it and bringing it to the base branch is up to you. Turning Ghosts off lets running steps end and starts no more. **Page per finished tree** writes an HTML page into the Workspace when a Ghost tree finishes.

The Ghosts panel has the switch, the models for **Build** and **Review**, a **List** or **Tree** view and, while a Ghost works, **Stop all**. A queued row says why it waits. The Ghosts of one allowed tree share one result card, which shows once a part failed, every part finished or the tree stopped.

A Ghost step runs with your user, project and local Claude settings, so your skills and hooks apply; after a step changes the repository's `.claude` files, later steps use your user settings only, without the repository's `CLAUDE.md`.

In the Ghosts panel, **Open** takes a Ticket over: the running step stops after its present tool call, and the conversation resumes in a pane in the Ghost's worktree, with a number like any Session. **Give back** (in the panel or the Session's menu), or closing the Session, lets the Ghost go on from what is in the worktree; uncommitted work is committed by it first. While a Ticket is taken over nothing is started for it.

Letting a Ghost work on a parent Ticket (its **agent-ready** switch) covers the Tickets below it. Switching one of those off keeps Ghosts away from it and everything below it, until you switch it on again. A step already running there finishes and is recorded; no further step starts.

## Ghost pull requests

After a clean review, `kiln ghost start` pushes the Ghost's `ghost/` branch and opens a pull request with the agent's title and body. It needs `gh`, signed in, and an `origin` on GitHub. It never pushes to `main`, `master`, `development` or `develop`, and runs no git hooks of the repository when it pushes.

- **One per sub-Ticket.** A sub-Ticket that depends on another of the same repository starts from that one's branch, and its pull request says so ("Stacked on ..."). With `one_pr = true` in the repository's `[[repos]]` entry, the sub-Tickets of one repository are commits on one branch with one pull request.
- **Checks:** Kiln asks GitHub every minute, every five minutes after ten. A failing GitHub Actions job's name and shortened log go back to the Ghost. Passing checks count from five minutes after the push, since a later workflow may not be listed yet.
- **Merging** needs all of: `merge = "when_green"` for the repository; at least one check that passed (a skipped one does not count), and none failed or pending, on the reviewed commit; GitHub saying it can be merged; and, for the four branches above, this exact line in `CLAUDE.md` or `AGENTS.md` **on the base branch**, with `<branch>` replaced: `Kiln Ghosts may merge pull requests into <branch> when CI passes and the review is clean.` In every other case you get a pull request card, and **Merge** there is your approval. The line does not count in a code block (also one made by indenting) or an HTML comment.
- **Stacks** merge from the bottom. Kiln then moves the next one onto the base and waits for its checks again. With `method = "squash"` it rebases; a conflict goes back to the Ghost.
- **After a merge** the Ticket is closed with the pull request's address, the worktree removed and the remote branch deleted unless something is still based on it.

`kiln ghost start` ends when nothing is left to ask GitHub about. A pull request you merge from its card is picked up the next time it runs.

## Settings

Open with **Settings** (`Ctrl+,`, macOS `Cmd+,`): Workspace, theme, shell, status bar items, browser tool command, Show Tickets, agent command, reviewer and its command and time limit, Done retention, Terminal text size, Cards for finished Sessions, notifications, keep awake, idle alert, sounds, external ticket prefixes, no code comments.

Settings opens as a column beside the terminals, which keep running; where there is no room for it, it covers them as a page. Theme, terminal text size, status bar items and their text size, panel sides and the top bar's buttons show on the real window before **Save**, and **Discard** puts them back. Every other setting applies on Save.

**Terminal text size** sets the text of every terminal, 9 to 28 points, 14 by default, with the minus and plus buttons. It shows live before **Save**, and **Discard** puts it back; Save applies it to every open terminal, which keeps its scrollback. Text outside the terminals does not change.

**Theme** is System (the default, which follows a change while Kiln runs), Light or Dark. It shows live before **Save**, and Save applies it to every window. Terminals stay dark in both.

**Shell** is the system's (PowerShell, else `cmd`, on Windows; your login shell elsewhere), one of those found on this PC, or a command of your own. It is used by new terminals only; open ones keep theirs. Saving a shell that is not there gives an error.

**Status bar items** switches off single items: the 5h, 7d and spend limits, cost today, tokens, model, context, cache time, lines, the check button, the activity button and running processes. What needs you and the **Cards** button always show. **Status bar text size** sets the bar's text, 11 to 18 px.

**Keep the computer awake while Claude works** (on by default) stops the computer from sleeping by itself while any Session works, and for 30 s after the last one stopped; the screen may still turn off. A Claude that is idle or waits for you, and a command in a shell such as a dev server, do not count (with a paired phone, see [Phone](#phone)). Linux needs `systemd-inhibit`.

**No code comments** lists repositories where agents are told to write no code comments. **Add repository…** takes any folder inside one, a worktree too, and stores its main checkout; linked worktrees are covered. Up to 10. Nothing is removed from existing code, and it applies to Sessions started from then on. If the paths are too long to name them all to an agent, Settings says so.

All keys of `settings.toml` are in [FORMATS.md](FORMATS.md). The file is in:

| OS | Folder |
| --- | --- |
| Windows | `%APPDATA%\Kiln\config` |
| macOS | `~/Library/Application Support/Kiln` |
| Linux | `~/.config/kiln` |

`KILN_CONFIG_DIR` and `KILN_DATA_DIR` override the Settings and local data folders.

## Keys

**Settings, Shortcuts** lists the keys you can change. Press **Change**, then the new keys (`Esc` cancels); **Reset** puts one action back, **Reset to default** all of them. They apply on Save. Refused: a key that types text, `Ctrl+C`, `Ctrl+D`, `Ctrl+Z`, keys the system keeps, and the keys Kiln does not let you change (Settings, Quit, Session numbers, quick-open, save, copy). If another action has the key, Kiln offers to swap the two. A key that terminal programs use is allowed with a note. The table shows the defaults.

| Action | Windows, Linux | macOS |
| --- | --- | --- |
| New shell | `Ctrl+Shift+T` | `Cmd+T` |
| Quit Kiln | `Ctrl+Shift+Alt+Q` | `Cmd+Q` |
| Close tab | `Ctrl+Shift+W` | `Cmd+W` |
| Close pane | `Ctrl+Shift+Q` | `Cmd+Shift+W` |
| Split right / down | `Ctrl+Shift+D` / `E` | `Cmd+D` / `Cmd+Shift+D` |
| Maximise the pane / bring the split back | `Ctrl+Shift+M` | `Cmd+Shift+M` |
| Focus pane | `Alt+Shift+arrows` | `Cmd+Alt+arrows` |
| Next / previous tab | `Ctrl+PageDown` / `PageUp` | `Cmd+Shift+]` / `[` |
| Copy in a terminal (with a selection) | `Ctrl+C`, `Ctrl+Shift+C`, `Ctrl+Insert` | `Cmd+C` |
| Interrupt the program | `Ctrl+C` (nothing selected) | `Ctrl+C` |
| Paste text, or an image into Claude | `Ctrl+V`, `Ctrl+Shift+V`, `Shift+Insert` | `Cmd+V` |
| Select | drag; `Shift`+drag while a program reads the mouse | the same |
| Select a word / line | double / triple click | the same |
| Extend the selection | `Shift`+click | the same |
| Copy / Paste menu | right-click (`Shift`+right-click while a program reads the mouse) | the same |
| New line in Claude's prompt | `Shift+Enter` | `Shift+Enter` |
| Start / end of line | `Alt+Left` / `Alt+Right` | `Cmd+Left` / `Cmd+Right` |
| Move / delete by word | `Ctrl+Left`, `Ctrl+Right`, `Ctrl+Backspace`, `Ctrl+Delete` | `Option+Left`, `Option+Right`; `Ctrl+Backspace`, `Ctrl+Delete` |
| Delete to start of line (Claude's prompt) | `Ctrl+Shift+Backspace` | `Cmd+Backspace` |
| Tab to new window / re-dock | `Ctrl+Shift+O` / `R` | `Cmd+Shift+O` / `R` |
| Ticket sidebar (Tickets on) | `Ctrl+Shift+B` | `Cmd+B` |
| New Ticket / filter | `Ctrl+Shift+N` / `L` | `Cmd+N` / `Cmd+Shift+F` |
| Find in a terminal | `Ctrl+Shift+F` | `Cmd+F` |
| Go to the Session with that number | `Ctrl+1` to `Ctrl+9` | `Cmd+1` to `Cmd+9` |
| Focus the Session bar | `Ctrl+Shift+J` | `Cmd+Shift+J` |
| Open the start box | `Ctrl+Shift+K` | `Cmd+Shift+K` |
| Diff sidebar | `Ctrl+Shift+G` | `Cmd+Shift+G` |
| Search past Sessions | `Ctrl+Shift+S` | `Cmd+Shift+S` |
| Quick-open a file | `Ctrl+P` / `Ctrl+Shift+P` | `Cmd+P` |
| Open the path under the pointer | `Ctrl`+click | `Cmd`+click |

## The `kiln` command

Inside a Session, `kiln` is on the agent's `PATH`. Elsewhere: the Linux `.deb` installs `/usr/bin/kiln`; on Windows it is `%LOCALAPPDATA%\Programs\Kiln\kiln.exe`; on macOS `/Applications/Kiln.app/Contents/MacOS/kiln`. See [CLI.md](CLI.md).

## Troubleshooting

- **The agent is not found (macOS, Linux).** Opened from Finder or a desktop menu, Kiln asks your login shell (`$SHELL -i -l`, at most 3 seconds) for its `PATH`. If your profile is slow or sets `PATH` some other way, put the agent's full path in the agent command.
- **A console window flashes (Windows).** The installer's shortcuts start `kiln-launcher.exe`, which opens none. Starting `kiln-desktop.exe` yourself, or from a taskbar pin of the running window, can flash one briefly; pin Kiln from the Start menu instead.
