# Phase 45: Status bar and Session bar fixes

Asked: the bar was not narrowed to its two buttons, the Claude button lacks Claude's icon, in and out tokens run together, three models are named, and "Needs you" shows for a Session that needs nothing.

## 45.1 Status bar (builder)
- Files: `crates/app/src/ticker.rs`, `ticker_model.rs`, `status_bar_model.rs`, `waiting.rs`, `e2e/status_bar.rs`, `docs/UI.md` ("Status").
- **Tokens:** `↑ in 55M │ ↓ out 312k │ 91% cached`. A thin rule with equal space on both sides between the three. "eff" becomes "cached"; its tooltip keeps the definition. In a narrow window the three go together, as today.
- **Model:** only the focused Session's. None for a shell, or before it is known. The other models stay in the usage table, which the tokens open. `MODELS_SHOWN` and "+n" go.
- **Needs you:** only for a permission prompt, a question or an open Decision card that is not put aside. Cause today: `needs_you` takes every `SessionAttention::waiting`, and Claude Code's `idle_prompt` notice (36 of 40 notices in the user's logs) sets it too. `waiting.rs` already knows a finished turn from a question for the Session bar: use that one rule in both places. "Tickets awaiting" stops counting finished turns the same way.
- **Card button:** always there, quiet and without a number when nothing is open. It opens the panel, so the panel can always be reached and closed.
- Tests: `idle_prompt` alone, after a permission, and after a resumed Session with no message sent: no chip; a permission, a question, a card: one chip; model with a shell focused; token widths in `fit`.
- Done when: a Session resumed and left alone for 2 minutes shows only its clock in the Session bar.

Decisions (45.1):
- The card button is an inbox icon before the chips, outside their scroll, never numbered; the decision and info chips keep the numbers. It opens the panel on all cards.
- The bar is therefore always shown, also with no terminal and no usage.
- The focused model is no longer bold: it is the only one.
- A wait that only a status report knows of has no start time and sorts last in the "Needs you" list.
- "Tickets awaiting" still counts decisions from the cards' Ticket field.
- A live terminal with a Session and no typed agent counts as Claude for waiting: it runs the agent itself. One whose agent exited does not.

Left for 49.1 (review findings of 45.1):
- `ticker_model.rs` `wait_facts`: take the message and time only when the wait kind matches, and key on Session plus kind, so the chip does not pulse twice.
- `ticker.rs` `render_cards_button`: after a tab or filter switch in the panel, a press jumps back to all cards instead of closing it.

## 45.2 Narrow Session bar and Claude's logo (builder)
- Files: `crates/app/src/session_bar.rs`, `crates/app/src/assets.rs`, `crates/app/src/tokens.rs`, `e2e/bar.rs`, `docs/UI.md` ("Terminals").
- **Width** 68 px, fixed, no expand control: the two 28 px buttons with 4 px between and 4 px around.
- **Entry:** the icon and the number. File, diff and document tabs: the icon only, the name in the tooltip and accessible name.
- **Marks** (waiting, idle, warnings) become one badge on the icon's corner, the most urgent first: waiting, warning, idle. The tooltip lists all of them.
- **Moved into a right-click menu** (also the menu key and Shift+F10): Session card, Browser, Close. A middle click still closes. The folder button goes; its job moves to the right-click of the Claude and Shell buttons (its present popover until 52.1 replaces it).
- **Groups:** Sessions sit under their folder's last name part, caption size, muted, cut at the end, full path in the tooltip. Groups are in the order of their first Session; files, diffs and documents come last, without a heading. Two folders with the same name: the parent goes in the tooltip.
- **Logo:** Claude's mark in its own orange wherever Kiln says "this is Claude": the button, entries, Session cards. Only as a label for Claude, never as Kiln's branding; `README.md` says it is Anthropic's trademark. `kind_icon` keeps its crossfade.
- Check first: the mark's official SVG and Anthropic's rules for using it, and its contrast on both themes. If the rules do not allow it, keep the spark and tell the user.
- Tests: width; badge order; menu actions by keyboard; grouping when a Session's folder changes, which moves the entry without losing focus; accessible names.
- Done when: with 12 Sessions in 3 folders the bar is 68 px wide and every action is reachable without a pointer.

### Decisions (45.2)
- Logo: the check failed. Anthropic's [Trademark Guidelines](https://www.anthropic.com/legal/trademark-guidelines) require prior approval to use its logos, so Kiln keeps the spark and adds no Claude mark. Approval can be asked from marketing@anthropic.com.
- The right edge's 1 px border counts as part of the 4 px on that side, so both buttons fit in 68 px.
- "Sessions" in the grouping are all terminals, shells too. One with no known folder comes first, without a heading.
- The badge sits on the icon's top right corner. An exit code and "has a browser page" are no marks: they are in the tooltip and accessible name.
- Menu items show only when they apply: Session card for a Claude Session, Browser while a page is open, Close always.
- Unsaved edits of a File or document tab are a dot badge; an exited terminal's number is struck through.
- A popover closes when the focus leaves it, and the focus stays where it went.
- A "focus the Session bar" shortcut is added in 46.2, so every action is reachable from a focused terminal.
