# UI and motion decisions

Decided by the user on 2026-12-21. They apply to all new and changed UI in `app`. Do not drop one silently: if GPUI cannot do it, use the closest version and say so in the commit message.

The names are the user's. The explanations are a working reading of them; the user can correct them.

## Visual target

Decided by the user on 2026-12-21: the app should look like the window illustration in the [What Kiln is](https://claude.ai/artifact/AY7RkVyYG3LSpHb2KkwbHG) artifact (slug `4d3a43f2-84c5-45cf-8d90-84fe7aa3db17`, source `project/Main.dc.html`). The current UI does not. Scope and details: [UI-OVERHAUL.md](UI-OVERHAUL.md). The illustration uses sample data and is not a spec of behaviour.

## Motion

- **Pulse to confirm**: when an action succeeds, the element acted on pulses once. Prefer this to a separate toast.
- **Expand the same element**: details grow out of the element that was clicked (card, chip, row) and collapse back into it. Do not open a second, unrelated surface for the same thing.
- **Crossfade icons with blur**: when an icon changes state, the old one fades and blurs out while the new one fades and sharpens in. No hard swap.
- **Rubber band past the edge**: scrolling or dragging past a limit stretches with resistance and springs back. No dead stop.
- **Reveal with masks**: content appears by a moving clip edge, so it is uncovered in place and does not shift the layout.
- **Stage the focus**: one thing leads at a time. Bring in the primary element first, then supporting ones, and quieten the rest.

## Interaction laws

- **Fitts's law**: frequent and important targets are large and close to where the pointer already is. Hit areas may be larger than the visible control. Keep destructive actions away from common ones.
- **Hick's law**: show few choices at once. One clear primary action; put the rest behind expansion or a menu.
- **Doherty threshold**: respond to every input within 400 ms. If the work takes longer, show feedback within that time and keep the UI thread free. Animation never delays input. Ticket writes and card resolution run off the UI thread, one at a time in the order asked (`app/src/writes.rs`); a repeat of the latest write still waiting is dropped, and "Saving" appears after 150 ms. A Ticket's Start Session and the bar's Claude button ignore a second press while starting.

## Terminals

- A terminal is marked as **Claude** (spark, accent colour, round number) or **shell** (prompt, grey, square number) in the Session bar, by what runs in it now. The marks crossfade.
- Decided by the user on 2026-12-22: there is no tab strip above a pane and no header above a terminal (the folder line below replaces the second part). The Session bar is the only tab list (terminals by number, then File, diff and document tabs) and the status bar is the only status bar. The **Claude** and **Shell** buttons are side by side, icons only: 24 px high, in a 28 px hit target. A terminal's entry shows its mark and number only; its kind, title, Ticket and folder are in the tooltip. File, diff and document tabs keep their titles.
- Asked by the user on 2026-12-23, newer than the line above: a pane with a terminal in front has one quiet line above it, 20 px high, caption size, muted: the folder, then the branch, and nothing else. It is there before the folder is known, so the terminal does not resize. A long folder loses its middle and the full path is in the tooltip; a branch with no room is dropped first. A press focuses the pane, and the shade of an unfocused pane covers it. File, diff and document panes have no line.
- A file never covers a terminal. It opens in the tab that shows it already, else in the pane of the window that shows File, diff or document tabs (the focused one first), else in a new pane taking the right half of the focused one, or the lower half when the halves would be under 480 px wide. The `x` at the right end of the file's header (28 px, "Close") asks first about unsaved edits; closing the last tab closes the pane.
- Closing a terminal that is `Working` or runs a `Command` (`core/src/work.rs`), from the bar, a shortcut, closing its pane or quitting (closing the window keeps such terminals running instead, ADR-0016), asks in a banner above its pane (above all panes of the main window when quitting), revealed with a mask (`app/src/close_prompt.rs`): **Keep it open** (primary, has the keyboard; Enter and Esc) and **Close** set apart (Tab or an arrow, then Enter). A repeated shortcut does not close. The tab comes to the front first; several terminals get one banner; unsaved edits are asked about first. It goes by itself when the work ends.
- In the bar, the focused tab has the accent border, a tab in front of another pane is outlined and a hidden one is bare. The `x` shows under the pointer; a middle click closes too. A Session with a browser page open has a globe button on its entry.
- A Claude Session left without a message (the idle alert) has a steady muted clock on its Session bar entry, with "no message for a while" in the tooltip and accessible name. No red, no blinking. A conversation emptied by `/clear` is not alerted, and shows no time and no context %, until something is sent to it.
- A Claude Session that waits on the user (permission, a question, an open Decision card not put aside; not a finished turn) has a steady blue hand on its Session bar entry, with "needs permission", "has a question" or "has a decision for you" in the tooltip and accessible name. Its pane has a blue border and a tag with the same words at the top right, which takes no input, is not dimmed and does not resize the terminal. Both go once answered. With the idle alert up too, both show.
- In a split, the panes without the focus are darkened; a single pane never is. The shade takes no input.

## Diff tabs

**One column** and **Two columns** in the header, 28 px, one choice for all diff tabs; the diff sidebar stays in one column. Two columns are one list, so the sides cannot drift apart: removed lines left, added right, paired by position, a side without a line hatched; headers and gaps go across. Both sides scroll sideways together. Under 700 px the tab shows one column and the header says so.

## Title bar

One button component (`toolbar.rs`): icon and label on a bordered surface, accent while its panel is open, all 28 px high. Panel toggles sit together; after a rule at the far end, the mute bell and Settings (both icon only, tooltip). The bell is one click, no menu; its icon crossfades to a struck-through bell while muted. Below 820 px of window width every button is icon only, with a tooltip.

## Search

**Search** (magnifier) is the first of the title bar's panel buttons; Ctrl+Shift+S (Cmd+Shift+S) does the same. One box opens where quick-open does, in whichever window has the keys, and never beside it (`app/src/search_panel.rs`). Results come 150 ms after the last key, and an older answer never replaces a newer one. A row is Session, Ticket and date, muted, over the best excerpt with its match in bold, two lines at most. Up, Down, Enter and Esc; a press outside closes it, on the title bar too. It is never open together with the card panel, the activity log, the check log or the usage table: opening one closes the other. The line under the list says what can be searched, "Nothing found" or "Still reading older Sessions". No filters. Enter on a living Session focuses its terminal; on an ended one it opens its card in the Sessions view, first in the list and with the keyboard, however long ago it ended, until the panel closes.

## Restore offer

One line above the panes of the main window, revealed with a mask, when the last run left terminals: what there was, what the next message in each Claude conversation re-reads and whether the cache has expired, then **Restore last Sessions**, **Choose…** and a close button, whose tooltip says the offer does not come back. **Choose…** grows the list out of the line: a check box per terminal; one that cannot come back is off and says why, and the button reads **Restore selected**. While it runs the line says "Restoring 2 of 5". Nothing is started without a click.

## Todo panel

Docked right of the terminals, 320 px, revealed with a mask. Edits show at once and are written through the write queue; a row pulses once its write lands. Dragging highlights where the item goes. Delete and Clear done are undone from a bar at the bottom instead of asking first.

The quick-add line has one control of three segments beside it, H, M and L, each 28 px with a tooltip and an accessible name (`High priority`). Medium at first; the choice lasts until the panel closes; Up and Down in the line change it, and a typed `!low` wins for that line only. The priority colours (`tokens::priority_high`, `priority_medium`, `priority_low`) go on the group headings and fill the chosen segment, never without the letter or word; rows keep their text colour.

## Status

Hit targets are at least 28 px (`HIT_TARGET`): `small` and `xsmall` buttons take `.h(HIT_TARGET)`. In fixed-height rows the target reaches over plain neighbouring lines (diff expand row, markdown task box). Exception: split, sidebar and diff dividers keep a narrow grab area so they do not take text selection or clicks from the panes beside them.

Checked in 9B.2. GPUI 0.3.0 has no element blur, so icons crossfade with opacity and scale. Not met: rubber band on virtualised lists (ticket list, diff rows) and terminal scrollback.

Terminals keep a 12 px gutter at the right edge for a draggable scrollbar, shown whenever there is scrollback (a press on the track pages). A full-screen program (alternate screen) keeps its own history: when it reads the mouse the gutter holds a relative thumb, which rests in the middle, turns a drag into wheel notches and springs back. Claude Code is started with its classic renderer by default, so it has real scrollback.

The status bar is the one bar of a window: the focused Session's Ticket and Working Doc buttons at the left (folder and branch left it on 2026-12-23 for the line above each terminal), attention chips, usage at the right. Meters are green, amber from 75% and red from 90%. Each section has its own text colour, so they can be told apart (2026-12-23; `tokens::status_bar`, light and dark, at least 4.5:1): the chips, 5h, 7d, spend, cost, tokens, cache and lines each one; a model by family (Fable pink, Opus purple, Sonnet light blue, Haiku mint, others grey); context green, then amber and red at the meter's 75% and 90%. No section colour is the amber, red or waiting blue, "Needs you" keeps its accent fill, reset times and rules stay muted, and nothing flashes. Usage is in groups, a thin rule between those that show anything (2026-12-23): the 5-hour and 7-day limits, each in a bordered box with its label, meter, percentage and reset time; the spend limit in the same box, cost today and the Session's cost; today's tokens (`in`, `out`, `eff`, the share of input read from the cache); the models used today by short name, at most three and then "+n", the focused Session's in bold; then context, cache time and lines. In a narrow window the parts drop in this order: lines, Session cost, models, reset times, tokens, cost today, cache, spend, 7d, context, 5h; a box loses its reset time first and is otherwise whole or gone (`app/src/status_bar_model.rs`). The chips scroll.

A click on the tokens or the models grows the usage table out of the bar (`app/src/usage_panel.rs`): for today, the 5-hour window and 7 days, a row per model and then per Session with its models, with columns in, out, cache read, efficiency and cost (about). Claude Code reports a Session's cost only as one total, so it stands beside the Session's name. Esc, a second click or a click outside closes it; it, the check log and the card panel are never open together.

What the Sessions left running has a quiet button after the focused terminal's buttons, `2 running`, for all Sessions together, only when there is something (`app/src/processes_panel.rs`); it drops after the other left buttons except the Working Doc one. A click grows the list out of it, those whose terminal is closed first, then by Session: Session number, command (in full in its tooltip), folder, how long, "terminal closed", listening ports as `:5173`, which open `http://localhost:5173` in the default browser, and **Stop** set apart at the right. Stop asks nothing. The row says "Stopping", then pulses and goes, or says why not under the command. The list closes on Esc, a second click, a click outside or when nothing is left; it, the usage table, the check log, the activity log, the card panel and the search box are never open together. Ports are read only while it is open.

The activity log (`app/src/activity_feed.rs`) is closed until asked for: new steps do not bring it up. It opens from the Activity button (history icon, 28 px, tooltip) after the check button, shown for a focused Claude Session with at least one step, and grows at the bottom right above the bar with up to 30 steps, newest at the bottom. It goes away by itself 8 s after the last step or after the pointer was last over it, whichever is later; also on Esc, a second press, or when another terminal gets the focus. It leaves behind a mask. It, the check log, the usage table and the card panel are never open together. In a narrow window the button drops just before the check button.

After the Ticket and Working Doc buttons, a focused Claude Session has one check button (`app/src/checks_panel.rs`) for its latest test run, or without one its latest build or lint: `745/745 pass (kiln/*)`, `3/745 failed (kiln/*)`, `tests pass`, `tests failed`, `tests running`, `tests ran, result not seen`, `build pass (kiln/*)`. "Pass" is only written when the result was seen. Without any run it reads `no test run seen`, muted, once the Session changed a file; otherwise there is no button. A run that files changed after keeps its words, muted, with ` · 3 files changed since`. Colour is on the icon only, always with the words: a green check for a current pass, a red cross for a fail, a muted clock for the rest. The icon crossfades and the button pulses once when a run ends. In a narrow window the scope goes first, then the changed count shortens to ` · stale` (both before the reset times); the button itself goes after the usage figures and before the Ticket buttons. A click grows the log out of the button: newest first, at most 50 rows of time, command (in full in its tooltip), scope, result and duration.

## Usage lines

One quiet line, muted caption text, says what was used (ADR-0018, `app/src/usage_line.rs`): `1.2M tokens · 3 Sessions` in the Ticket detail, on the open Session card (the Session's own, then `TIX-1 · …` for its Ticket; a Session without a Ticket has its own only, and a closed card has none) and under the header of the card panel's Cards view while "Only TIX-1" is on. The number is every token: input, output, cache write and cache read, as `kiln usage` counts them. A click grows the line in place into those four, then each model with its four. No colours and no meters: there is no limit to measure against. Missing data is said, never written as 0: `1.2M tokens · 2 of 5 Sessions not recorded`, and `not recorded` when nothing is known. The poll reads it off the UI thread, only for the lines on screen, so a line appears with the next poll.

## Ticket timeline

**Timeline** is a folded section of the Ticket detail (`app/src/timeline_view.rs`) that grows in place: newest first, a muted row per day (UTC), and one line each of icon, time, Session (`#2`, or the end of its ID once it has no terminal) and text, in full in its tooltip. Colour is on the icon of a pass or a fail only. An edits line grows into its files. It is read on opening and every 5 s, off the UI thread, 50 lines and then **Show older**. What is being read does not move: while the pointer is over the lines, or the heading is scrolled out of view, new lines wait behind **Show n new** in the heading's own row.

## Session cards

The card panel's **Sessions** view (`app/src/live_card.rs`): one card per agent Session, running ones first by number, then those ended in the last 24 hours. One is open; a closed card shows its header ("Session 2 · TIX-1 · Waiting") and one line: the permission, else what it is doing, else how it finished. An open card reads: header with "Go to terminal", the permission asked (amber border, scrolls, never shortened), warnings, asked, why and doing or finished, plan, changed files, checks. Text is plain except finished, which is Markdown. The plan and the changed files fold after five rows. At the right of an open card's header, muted: the time in the phase and the context, "working 12 min · context 41%", with a thin meter under them for the context, green, amber from 75% and red from 90%. A closed card shows the time only. What is not known is left out, and working, waiting and done look alike: never red, never blinking. A Claude entry of the Session bar keeps its mark and number; its tooltip has the same line as a second line. The status bar keeps showing the focused Session's context. It updates in place at the poll's pace; new text is revealed with a mask, and the order holds while a card has the focus.

It opens from the 28 px card button on a Claude entry of the Session bar (the panel grows from where it was pressed), from "Session" in the status bar (which drops before the models in a narrow window), or from "Show Session" on a result card. A second press closes it. A shell has no card. Closed, it reads nothing.

## Warnings

Amber with a triangle icon, always with words (`app/src/warnings_model.rs`). The focused Session's unseen warnings come up by themselves at the bottom right, without the steps, and with the activity log open are pinned above them: newest first, at most three and then "+n", each with a 28 px "Seen" button (a destructive command in a shared checkout is one row that says both), and they stay until seen, also when the log closes; the step stays in the log, marked. A Session bar entry with unseen warnings has a small amber triangle and says how many in its tooltip, apart from the red idle ring. A file in the diff sidebar that another live Session also edited says "also Session 2" in muted text. No sound, notification or card, and nothing blocks a command.

## Decision cards

Asked by the user on 2026-12-23: a card carries enough to answer it without opening the Session (`app/src/cards_panel.rs`). Top to bottom: Session and Ticket, with the age at the right (the Session part focuses its terminal); the question; the one-sentence answer; a row per option (radio mark, label, "Recommended" tag; "Gives up ..." and "Gets ..."); the evidence, folded; a text box (agent cards); what the chosen option does; the buttons. Colour marks only the tag and the chosen row, and nothing is chosen at first. Agent text is plain text. Evidence folds out in place: a file opens in a File tab at its line, the diff opens the diff sidebar, the image is shown at panel width.

Choosing a row sends nothing; the primary button, which names the chosen option, sends. Agent cards also have Something else (on once there is text) and Decline, set apart; every Decision card has Later. With the card itself focused, `1` to `3` choose, Enter sends, `L` puts aside and Esc goes back; these keys do nothing from the text box or a button. In the text box Ctrl+Enter (Cmd+Enter) sends the choice with the text as a note, or something else when nothing is chosen, and Esc goes back to the card. The text is kept until the card is answered, not on disk. An answered card pulses, folds to its question and the answer given, shows its delivery state, and stays until the panel closes. Put-aside cards sit under a folded "Put aside (n)" and are not counted as open; a quiet "n put aside" chip leads back to them. Text typed on a card that is answered or replaced elsewhere is shown with that message until dismissed.

Order: open, then put aside, then resolved; Decisions before Info; urgent first, then the oldest. While a card has the focus the list keeps its order and new cards go to the end. A card written before these fields draws its old text where the answer would be.
