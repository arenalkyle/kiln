# Cards, bars, panels, Ghosts and speed

## The idea, in the owner's words (2026-12-25)

> Our next plan must be to fix the open minor items in the queue, then continue the speed work: get CI and token use down further and record it in speed-tracking.html. Ask me before anything that drops tests or platforms. I'll report any bugs from testing phone notifications and the graph view.
>
> - session bar on left (icons like a clock (i think it's the timer for not typing into a session) are smushed and collide with the number of the session.
> - the "Your own account" just needs to be the email or a nickname a user can write for the accounts. If we can, by default, use the accounts name that is set on it. fallback to email otherwise. I also want the Start button at the top right of the bar that appears out, with the accounts being a scrollable list on the right side of it i think. it's just a poor visual that we have currently for UX.
> - I want the ability to turn Ghosts to appear on the top bar in my settings, like how it is currently. I also want an on/off button with the Ghosts sidebar that appears so I can dispatch. A little icon or something showing when it's being worked on should also appear.
> - session cards still need significant improvement. the UI of them is terrible and it should appear more like boxes: (image 1, an example of the card). We show like what we added, what we removed, maybe like a UI improvement, before and after screenshots that can open wide, desc, ticket # if associated, cost, efficiency, etc. Session cards are a end of the session, here is what we did! Pictures, screenshots, etc. boost the interactiveness of this. Some people may use ghost and just wnat session cards or some html file after a full tree is done. Or not!
> - cards from the Application that inspired us looks like this: (images 2 and 3)
> - old decisions that have been moved past or outdated need to be removed. I have 2 decisions that are awaiting me but they're old and weren't waited on or ever asked about, so theyre still sitting there.
> - The per session in my usage in the bottom just doesn't feel like "per sessions" are useful to show. That doesn't really help a user down there. We also need to better differentiate the different in columns.
> - There are currently 2 buttons on our status bar that open the cards. I also think the "Session" button there is useless. The single inbox and then #s or notes to the side of it appearing is best. All being part of a single button that is unified, if text appears beside it, clicking that is 1 and the box around it includes the inbox icon too.
> - Catch Up button is poor and so is the "Since you last looked" in its entirety.
> - When Diff is opened, clicking to expand the diff on a file expands the view. It is not contained within the current bounds of it. Also, dragging on the sidebar to expand it wider does not allow me to beyond a certain point. At least should be able to fit 50% of the screen with any sidebar expansion. So, if I turn on "Catch up", "Diff" and "Tickets", all 3 can combine to 50% of the total Kiln window. If I have "Diff" open alone, it can also expand to 50% of the given window. If it's at 50%, and i open "Tickets", they both take 25% each by default. So, even splits. These inner windows can expand between each other.
> - Ghosts will use our own hooks, allowed ot use our skills, Ghosts are just the same as the normal session but just no output to user and the self-loop works on its own. Mainly I think we want Haiku agents over there? I think we can have a selector for the model type in the sidebar for it. Also can be in the settings as well
> - The bar for the usages by 5h and 7d need to be a little larger in width so I can see them better.
> - status bar needs to be able to have a font size, which increases the size of the bar. Along witht his, I think users should be able to drag to resize the status bar themselves too.
> - People should be able to re-order the buttons on the top by just dragging them. Right click the top bar should show things to disable. Right clicking on a button on the top or in the status bar should show the same options, with hiding too. So, hiding them. Their specific settings for them if we right-click so users don't need to also go into the settings.
>
> In this work for the plan, I want the plan to always have agents outputting their issues, where CI improvements can be made, what issues it was navigating the code, and further with all of that.

Pictures: [1, the owner's card sketch](images/1-session-card-sketch.png), 2 and 3, the app that inspired Kiln, are kept out of this public repository: `2-decision-card.png` and `3-decision-card-expanded.png` in the plan's private area, outside the repository.

## Requirements

### Ghosts
- **R-G1** (001) A Ghost step is started with the setting sources user, project and local, and Kiln's own hooks still run. `verify: test` for the arguments; `owner check`: one real Ghost run uses a personal skill and hook.

### Cards
- **R-C1** (002) An agent can fill in a result with added, removed, notes and pictures. Invalid input is refused with a message, and the Session goes on. `verify: test`: a full, a partial and an invalid result.
- **R-C2** (002) The card's Ticket, cost, tokens, time, diff and checks come from Kiln's records only. A missing figure is left out, not shown as zero. Without agent input the last message is shown. `verify: test`.
- **R-C3** (004) No Catch up button, section, command, setting or `claude -p` summary is left. A settings file with the old keys loads without an error. `verify: test`.
- **R-C4** (005) When a Session ends or its Ticket closes, its open Decision cards move to Passed with the agent's answer and no longer count in the inbox. A card a Ghost waits on stays open. A second start changes nothing more. `verify: test`: ended, closed, waiting Ghost, restart.
- **R-C5** (003) The card sits at the lowest Ticket containing all reported work. `verify: test`: one sub-phase, two sub-phases of one phase, two phases, two unrelated Tickets, Scratch with and without changes, an unknown Ticket ID.
- **R-C6** (003) Results of a Ghost tree join one open card, with a count of finished parts. The inbox count rises once, when the tree is done or stopped, or at the first failed part. `verify: test`: 3 parts done, 1 failed, restart midway, two Ghosts finishing at the same time.
- **R-C7** (003) Parts unfold inside the card, one at a time; failed and unfinished parts come first. `verify: test` for the order, `owner check` for the look.

### Ghosts, continued
- **R-G2** (006) A Ghost starts in a repository with committed hooks and raises no card for it. A run that changes a hook or a `.claude` settings file says so on its result card. `verify: test`: hooks in settings, in a skill's frontmatter, changed by the run.

### Usage panel
- **R-U1** (016) No Session rows. One row per repository with tokens and cost, today and 7 days. Work outside a repository is one row, "No repository". `verify: test`.
- **R-U2** (016) A top-level Ticket is listed when it or a descendant has usage in the last 7 days; its figures include descendants, each Session counted once. `verify: test`: only a grandchild worked on, 6 and 8 days ago, a deleted Ticket.

### Starting a Session
- **R-S1** (014) A click starts at once. Right-click, a 500 ms press, Shift+F10 and the new shortcut open the box and start nothing. The button's tooltip says so. `verify: test`.
- **R-S2** (014) One account: 360 px, no account list. Several: 580 px, folders left, accounts right, each list scrolling by itself (max 280 px); below 660 px of window width one column. Search and Start are on one line at the top and never scroll; the box has no title. No text is added to the Session bar. `verify: test`: 1 and 5 accounts, 20 folders, a 640 px window; `owner check` for the look.
- **R-S3** (014) Name order: nickname, `displayName`, `fullName`, email, "Main account" / "Account N". Blank counts as missing. A stored name equal to the account's email is no nickname, and sign-in no longer copies the email into the name. `.claude.json` is used only when its email equals the status email or that is unknown; a missing or unreadable file shows no error. Two equal names show their emails. One function serves the box, Settings, tooltips, usage, status bar and `kiln usage`. `verify: test`: each step, stale file, duplicates.
- **R-S4** (014) An account row shows the plan and 5h limit left, amber from 75% used, red from 90%; without a reading only the plan. A signed-out selected account turns Start into Sign in for Claude, not for a shell. `verify: test`.
- **R-S5** (014) An account picked by hand stays selected when the folder changes. `verify: test`: today it is cleared (C-007).

### Cards, continued
- **R-C8** (007) Only boxes with content are drawn: pictures only gives one box; an empty result gives the last message and one facts line. `verify: test` for which boxes are drawn; `owner check` for the look.
- **R-C9** (007) The card grows in place to the wide view and back with Escape. A click on a picture grows it, another opens it at window size with before and after compared; one picture alone opens alone. `verify: test` for the states, `owner check`.
- **R-C10** (008) Agent pictures win; without them the page pairs are used; without both there is no picture box. A missing or unreadable file shows its name, not an empty box. `verify: test`.
- **R-C11** (009) Save as page writes one self-contained HTML file with all agent text escaped. The tree setting is off by default and writes one page per finished tree, also after a restart, never two. `verify: test`: a script tag in the text, a missing picture, the setting on and off.
- **R-C12** (010) A decision card shows its options as a pick list with the default marked, a text field and buttons with shortcuts, and delivers the same answer as today. `verify: test` for the answer, `owner check` for the look.

### Ghosts, models
- **R-G3** (011) Without a saved choice, build and fix use sonnet and review uses haiku. The panel and Settings show and change the same value; it applies to the next step. `verify: test`: fresh settings, an old file with a choice, a change during a step.
- **R-G4** (012) The Ghosts button follows the top bar's own show/hide choice only. The panel's switch and Settings are one value. Off starts no new step. `verify: test`.
- **R-G5** (012) With one or more Ghosts working the button shows the moving mark and the count; with none, neither. `verify: test`, `owner check`.

### Bars
- **R-B1** (017) A dragged top bar order survives a restart. An unknown name in the saved order is ignored, and a new button appears at its default place. `verify: test`.
- **R-B2** (017) A hidden button is back after choosing it in the right-click list or in Settings. Settings cannot be hidden. `verify: test`.
- **R-B3** (017) A right-click or the menu key on any top or status bar item shows Hide, its settings and the list. `verify: test`: each item, listed from the two item tables; `owner check`.

### Terminal
- **R-T1** (022) Scrolled up, the button shows; at the bottom it does not. A click sets the offset to 0 and keeps the focus. New output while scrolled marks it and does not move the text. `verify: test`: Claude with a pinned prompt, a shell, a full-screen program.

### Side panels and Diff
- **R-P1** (013) Panels together take at most 50% of the window; one alone can be dragged to 50%. `verify: test`: windows of 1920, 1200 and 900 px, 1 to 4 panels, both sides.
- **R-P2** (013) Diff at 50% and Tickets opened: 25% each. A third panel: a third each of the width in use. Dragging the divider between two keeps their sum. `verify: test`.
- **R-P3** (013) Unfolding a file with a 2,000 character line leaves every panel's width unchanged; the line can be reached by scrolling sideways, or all of it is visible with wrap on. `verify: test`.
- **R-P4** (013) Widths and the wrap choice survive a restart and a resized window; an older ui.json loads. `verify: test`.

### Bars, continued
- **R-B4** (015) One card button at all times; with something waiting its text is in the same box, and a press on either part opens the cards. No Session item. `verify: test`.
- **R-B5** (015) Dragging the bar's top edge and the setting change one value, 11 to 18 px, saved and clamped. Items that do not fit drop in today's order. `verify: test`: 10, 11, 18 and 40 px, `owner check`.
- **R-B6** (015) The 5h and 7d bars are 72 px wide at the default size and grow with it. `verify: test`.
- **R-B7** (028) In the Session bar a status mark never overlaps the icon or the number, and neither moves when it appears. `verify: test`: numbers 1, 10 and 99 with each mark; `owner check` for the look.

### Agents and rules
- **R-A1** (020) Every agent brief asks for the Issues block, and a report without one is sent back. `verify: review`.
- **R-A2** (020) Every issue reported twice has a fix, or a line that says why not, before the plan ends; speed-tracking.html lists them with the measured gain. `verify: review`.
- **R-A3** (021) CLAUDE.md has a Planning section with these rules. `verify: review`.

### Speed
- **R-V1** (019) `rtk` is measured against Kiln's own output trimming on the same tasks: tokens that reach the model, failed and repeated calls, time. The owner gets the figures before any change to their settings. `verify: review`: the figures and how they were taken.

### Minors
- **R-M1** (018) Each open row of the files findings/06*.md is fixed and gets a test that failed before, or a reason why it has none. The list of rows is those files. `verify: test`.
- **R-M2** (018) Each "not checkable" row ends as fixed, closed with a reason, or on the owner's list. `verify: review`.
- **R-V2** (019) Median wall time of ten green `ci` runs on a ready pull request is 240 s or less, with at least as many tests run per system as before (1714 on macOS). `verify: review`: the run list.
- **R-V3** (019) Median tokens per sub-phase of this plan are 0.91 M weighted or less, counted as in speed-tracking.html. `verify: review`.
- **R-V4** (019) If a target is missed, the page says which levers were tried, their measured gain and what is left. `verify: review`.

### Ghosts, trees and agents
- **R-G6** (023) With a parent allowed, a Ready Ticket anywhere below it starts, also one an agent added in that tree. One outside, or moved in by an agent, does not start and asks. Label off: nothing new starts. Switching a covered sub-Ticket off keeps Ghosts away from it and everything below it, until the user switches it on again (038). `verify: test`: child, grandchild, added by an agent, moved in, label off while one runs, sub-Ticket switched off and on again.
- **R-G7** (025) With an own agent named `builder`, it is used in a Session and in a Ghost, and Settings says so. `verify: test`.

## Reality check

### Tools
- On main: `.github/scripts/check.sh`, `.github/scripts/merge-batch.sh`, `cargo nextest`, screenshot baselines from CI, `gh`, the wry helper for HTML, the page pairs of the Session's browser.
- Missing, added by this plan: `kiln result` (R-C1), a top bar order and hidden list in Settings (R-B1), a status bar size (R-B5), a first account name (R-S3).
- `speed-tracking.html` lies in an untracked folder. It moves to `docs/speed-tracking.html`, and Ticket kiln-1 points there (R-A2).

### Baselines
- `ci` on main at 8b0b238, run 51721934667: all jobs green, 326 s.
- Local rebuild 12.5 s, clean build 239 s, 1.82 M weighted tokens per sub-phase (docs/CI-SPEED.md, speed-tracking.html).
- Windows has no screenshot baselines, so the look of new views is compared on macOS and Linux only.

### Overlaps
- No unfinished plan in `docs/plans/`. Open pull request #19 changes STATUS.md only; this plan also edits it, so #19 is merged or closed first.
- Ticket kiln-1 (speed tracking) is taken over by this plan.
- Within the plan: `app.rs` is touched by R-B, R-P and R-G4; `ticker.rs` by R-B, R-C3 and minors 48 to 53; `cards_panel/` by all R-C. Work on one of these files runs one after the other.

### Lists
- Status bar items: `ITEMS` in `crates/app/src/status_bar_model.rs`, plus the card button.
- Top bar buttons: Search, Diff, Tickets, Todo, Ghosts, Mute, Settings in `crates/app/src/app.rs`; Catch up goes.
- Minors: the open rows of findings/06a to 06i.

### Producers
- Result content: the agent through `kiln result`; the instruction to use it goes into the Primer and the Ghost skill (R-C1).
- Cost: tokens per model from the usage record, at list prices. Checks, diff and time: existing records.
- Display name: `.claude.json` of each account. Limits per account: the readings the usage panel has.
- The agent's answer on a passed decision: the card's own `answer` field.
