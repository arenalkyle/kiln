---
id: SP-26
title: Right-click menus on both bars
kind: code
repo: kiln
model: sonnet
depends_on: [SP-23, SP-25]
base_sha:
status: done
---
## Goal
A right-click or the menu key on either bar, or on any item of it, opens one list that hides the item, sets it up and brings hidden items back.

## Read first
Read only these parts. SPEC R-B2, R-B3; decisions 017, 033.
- `crates/app/src/session_bar.rs:L247` (`is_menu_key`), L561-740 (menu, rows, popover, focus return): the pattern to follow.
> /// The menu key, or Shift+F10.
- `crates/app/src/status_bar_model.rs:L88`: `ITEMS`, `is_shown`.
> pub const ITEMS: [(&str, &str); 12] = [
- `crates/app/src/top_bar.rs`: `TopItem`, `TOP_ITEMS`, the button wrappers.
- `crates/app/src/ticker.rs`: `Ticker`, `shows`, `render`, `render_cards_button` and the functions that draw each item.
- `crates/app/src/app.rs`: `attach_terminals`, `open_settings`, `change_settings`.
- `crates/app/src/settings_view.rs`: `show_row`, `open_section_of`. A jump only works to a row that has a control.

## Files
- Create: `crates/app/src/bar_menu.rs`
- Modify: `crates/app/src/top_bar.rs`, `ticker.rs`, `app.rs`, `terminal_area.rs` (one event) in the same folder
- Wiring: `mod bar_menu;` in `main.rs`; `is_menu_key` in `session_bar.rs` becomes `pub(crate)`; a `pub(crate) fn has_row(key: &str) -> bool` in `settings_view.rs`
- Test: `crates/app/src/bar_menu.rs`, `crates/app/src/e2e/top_bar.rs`
- Docs: `docs/UI.md`, `docs/USER_GUIDE.md`

## Interfaces
Consumes: `TopItem`, `TOP_ITEMS`, `AppView::change_settings` (SP-23), `status_bar_model::ITEMS`, the status bar as SP-25 leaves it. Produces, copied from PLAN.md:

```rust
pub enum BarItem { Top(TopItem), Status(&'static str) }
pub fn entries(item: Option<BarItem>, top: bool, settings: &Settings) -> Vec<MenuEntry>;
```

Decided here (all derive `Clone, Debug, PartialEq, Eq`; `BarItem` also `Copy`):

```rust
pub enum MenuEntry {
    Hide(BarItem),
    Toggle { setting: Toggle, label: &'static str, on: bool },
    Open { label: &'static str, row: &'static str },
    Separator,
    Show { item: BarItem, label: &'static str, shown: bool, locked: bool },
}
pub enum Toggle { Ghosts, Notifications, Sounds, ResultCards }
pub fn apply(entry: &MenuEntry, settings: &mut Settings);
// terminal_area.rs: AreaEvent::BarChoice(MenuEntry)
// app.rs: AppView::choose_bar_entry(&mut self, entry: MenuEntry, window, cx)
```

Order in an item's list: Hide, its settings, `Separator`, one `Show` per item of that bar (`top` true: `TOP_ITEMS`, else `ITEMS`). On the empty bar (`None`): the `Show` entries only.

| Item | Hide | Own settings: toggle `T`, or Open "label" row |
|---|---|---|
| Search | yes | "Keyboard shortcuts…" `shortcuts` |
| Diff, Todo | yes | "Panel sides…" `panel_sides` |
| Tickets | yes | "Ticket settings…" `tickets_enabled`; "Panel sides…" `panel_sides` |
| Ghosts | yes | T "Ghosts on" `Ghosts` (`ghosts.on`); "Ghost settings…" `ghosts` |
| Mute | yes | T "Sounds"; T "Desktop notifications"; "Sound settings…" `sounds` |
| Settings | no | none beyond the line every top item ends with |
| `five_hour`, `seven_day`, `spend` | yes | "Accounts…" `accounts` |
| `cost_today`, `tokens` | yes | "Token settings…" `trim_output` |
| `model` | yes | "Model settings…" `models` |
| `context`, `cache` | yes | "Fresh Session suggestion…" `fresh_suggest_tokens` |
| `lines`, `activity`, `running` | yes | none beyond the line every status item ends with |
| `checks` | yes | "Reviewer settings…" `reviewer_cli` |
| `cards` (card button) | no | T "Result cards" (`result_cards`) |
| `needs_you` | no | T "Desktop notifications"; "Notification settings…" `notifications` |

Every top item's settings end with "Top bar settings…" `top_bar`; every status item's (not `cards`, `needs_you`) with "Status bar settings…" `status_bar_hidden`.

- A hidden name goes into `top_bar.hidden` or `status_bar_hidden`, once. `Show` flips it. `locked` (drawn disabled): Settings, and Tickets while `tickets_enabled` is false (`shown` false then).
- `Toggle` and `Show` keep the list open, rebuilt from the new settings; `Hide` and `Open` close it. Escape or a press outside closes it; focus returns where it was. Up, Down and Enter work.
- `bar_menu.rs` holds one list entity, used by the top bar and by each window's `Ticker`; it emits the chosen entry. The `Ticker` passes it on as `AreaEvent::BarChoice`. `AppView` subscribes with `subscribe_in`; for `Open` it shows the main window, opens Settings and calls `open_section_of(row)`; all else goes through `change_settings(apply)`.
- Every item gets a focusable, tab-stop wrapper that handles right mouse down (stop propagation, prevent default) and `is_menu_key`. The bar itself handles the right click for the empty list. The top item wrappers use focus handles held by `AppView`.
- Parts with no switch (account, session cost) open the empty-bar list.

## Tests
In `bar_menu.rs`:
- `every_top_item_offers_hide_its_settings_and_the_list` (R-B3): for each of `TOP_ITEMS`: the first entry is `Hide(Top(item))` (not for Settings), `Open` "top_bar" is there, there are 7 `Show`, and `has_row` holds for every `Open` row.
- `every_status_item_offers_hide_its_settings_and_the_list` (R-B3): for each of `ITEMS`: first `Hide(Status(name))`, `Open` "status_bar_hidden" is there, 12 `Show`, and `has_row` holds for every row.
- `what_needs_the_user_and_the_card_button_cannot_be_hidden` (R-B3): the lists of `Status("cards")` and `Status("needs_you")` hold no `Hide` and do hold their toggle and 12 `Show`.
- `the_empty_bar_lists_every_item_with_its_mark` (R-B2): hidden `["todo"]`, `entries(None, true, ..)` is 7 `Show`: Todo `shown: false`, Settings `locked: true`; `entries(None, false, ..)` is 12 `Show`.
- `choosing_a_hidden_item_brings_it_back` (R-B2): hidden `["diff"]`; `apply` of Diff's `Show` leaves `top_bar.hidden` empty.
- `hiding_twice_writes_the_name_once` (R-B2): `apply(Hide(Top(Diff)))` twice gives `["diff"]`; `Hide(Status("model"))` gives `status_bar_hidden == ["model"]`.

In `e2e/top_bar.rs`:
- `the_menu_key_opens_the_list_of_a_focused_button` (R-B3): focus the Diff button, press `shift-f10`: the list is open for `Top(Diff)`; press `escape`: closed, Diff focused.

## Steps
- [ ] Write the pure tests, `entries` and `apply`; they pass.
- [ ] Draw the list with its keyboard and focus behaviour.
- [ ] Wire the top bar and `AppView::choose_bar_entry`; the e2e test passes.
- [ ] Wire every status bar item, the empty strip and the event, in main and detached windows.
- [ ] Update the docs.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- Order and drag of the top bar (SP-23); no reordering of status bar items.
- Status bar size and limit bars (SP-25).
- What `result_cards` does (SP-39) and its Settings control.

## Stop and report when
Standard.
