---
id: SP-21
title: Session bar marks, and the ways to open the box
kind: code
repo: kiln
model: sonnet
depends_on: []
base_sha:
status: todo
---
## Goal
A bar entry's mark has its own place, and the start box has a shortcut that the buttons' tooltips and the docs make findable.

## Read first
Read only these sections. Requirements R-B7 and R-S1, decisions 028 and 033. Pattern to follow: `FocusSessionBar` from the keymap to the bar.
- `crates/app/src/session_bar.rs:L45-60`
> #[cfg(test)]

- `crates/app/src/session_bar.rs:L461-475`
> let subs = vec![

- `crates/app/src/session_bar.rs:L525-535`
> pub(crate) fn open_box(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {

- `crates/app/src/session_bar.rs:L754-797`
> hit_box()

- `crates/app/src/session_bar.rs:L1090-1122`
> let badge = badge(waiting.is_some(), warnings, idle, unsaved).map(|badge| {

- `crates/app/src/session_bar.rs:L1198-1235`
> .relative()

- `crates/app/src/terminal_area/keymap.rs:L263-272`
> name: "focus_session_bar",

- `crates/app/src/terminal_window.rs:L1134-1136`
> .on_action(cx.listener(|this, _: &FocusSessionBar, _, cx| {

- `crates/app/src/terminal_area.rs:L130-165`
> pub enum AreaEvent {

- `crates/app/src/sidebar.rs:L210-225`
> this.set_sessions(&all, cx);

- `docs/UI.md:L26-41`
> ## Terminals

- `docs/USER_GUIDE.md:L44`
> - Under the buttons is the only list of tabs, for every window: terminals by number, then File, diff and docum

- `docs/USER_GUIDE.md:L321`
> | Focus the Session bar | `Ctrl+Shift+J` | `Cmd+Shift+J` |

## Files
Modify: `crates/app/src/session_bar.rs`, `crates/app/src/terminal_area/keymap.rs`, `crates/app/src/terminal_window.rs`, `crates/app/src/terminal_area.rs`, `crates/app/src/sidebar.rs`, `crates/app/src/start_box.rs` (test accessor only), `docs/UI.md`, `docs/USER_GUIDE.md`, `MANUAL-CHECKS.md`
Test: `crates/app/src/session_bar.rs`, `crates/app/src/terminal_area/keymap.rs`, `crates/app/src/e2e/bar.rs`, `crates/app/src/e2e/start_box.rs`

## Interfaces
Consumes: `SessionBar::open_box(launch, window, cx)`.
Produces:
- Action `OpenStartBox`; `AreaEvent::OpenStartBox(WindowId)`.
- `KeyRow` named `open_start_box`, group "Terminals", action "Open the start box", `ctrl-shift-k` / `cmd-shift-k`, context `TerminalArea`.
- In session_bar.rs: `const KIND_PLACE: Pixels = px(18.0)`, `NUMBER_PLACE: Pixels = px(18.0)`, `MARK_PLACE: Pixels = px(14.0)`, `PLACE_GAP: Pixels = px(2.0)`; `fn button_tip(launch: Launch) -> &'static str`.
- Test only: `rows::PLACES` (bounds by terminal and place 0, 1, 2); `SessionBar.forced_marks: HashMap<TerminalId, Badge>`; `TerminalArea::renumber(&[(TerminalId, u32)])`; `StartBox::launch() -> Launch`.

## Tests
- `a_mark_has_its_own_place_for_1_10_and_99` (R-B7), e2e/bar.rs: terminals numbered 1, 10, 99, each with no mark, then waiting, warning, idle, unsaved. Every row is 60 px wide; from the row's left edge the icon place starts at 3 px (18 wide), the number at 23 px (18 wide), the mark at 43 px (14 wide), the same in all 15 cases.
- `a_tab_without_a_number_keeps_the_places` (R-B7), e2e/bar.rs: a File tab has icon, empty number and mark places at 3, 23 and 43 px.
- `the_start_box_key_is_ctrl_shift_k` (R-S1), keymap.rs: the row `open_start_box` has `("ctrl-shift-k", "cmd-shift-k")`.
- `the_shortcut_opens_the_box_for_claude_and_starts_nothing` (R-S1), e2e/start_box.rs: with a terminal focused press the key; the box is open, `launch()` is Claude, the filter has the keyboard, the terminal count is unchanged.
- `the_buttons_say_how_to_open_the_box` (R-S1), session_bar.rs: exactly "Claude. Right-click or hold for folder and account" and "Shell. Right-click or hold for folder and account".

## Steps
Root cause (R-B7): the badge is absolute at `right(-8 px)` over a 4 px gap, so it hangs into the number.
- [ ] Write the places test first and see it fail; add the test-only hooks it needs.
- [ ] Lay the entry out as three fixed, centred boxes (icon, number, mark) with a 2 px gap: 54 px in all. The mark sits in its box, no longer absolute and without its background disc; empty boxes stay. Keep the edge colour, pulse, tooltip and accessible name. Do not change the icon size or the bar's 68 px.
- [ ] The number stays the bold mono font at `text::SMALL` (12 px): JetBrains Mono advances 0.6 em, so "99" is 14.4 px and fits 18. If the rendered text does not fit, report it.
- [ ] Add the action, key row, event and the window handler; the bar calls `open_box(Launch::Claude, ..)` for its own window. Match the new event wherever `AreaEvent` is matched exhaustively. Opening starts nothing.
- [ ] Set both buttons' tooltips to `button_tip`; the accessible names stay "Claude" and "Shell".
- [ ] Docs: `docs/UI.md` (the Session bar bullet, and the bullet on an entry's marks: three places, no badge on the icon), the two USER_GUIDE places (key, and "badge on the icon"), one MANUAL-CHECKS line for the key.
- [ ] Report which screenshot baselines change; they are taken from CI, not made locally.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
The box's layout and keys (SP-22), account names (SP-20), status bar (SP-25).

## Stop and report when
Standard.
