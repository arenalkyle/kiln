# Phase 44: Groundwork

Three files are touched by almost every later phase. Splitting them first is what lets the rest run in parallel. No behaviour changes in this phase, except new settings keys nobody reads yet.

## 44.1 Split the terminal area (builder)
- Files: `crates/app/src/terminal_area.rs`, new files in `crates/app/src/terminal_area/`.
- Move code, change none of it. The type `TerminalArea` and its fields stay in `terminal_area.rs`; its methods go by concern:
  - `keymap.rs`: `KeyRow`, `KEYMAP`, `bind_keys`.
  - `poll.rs`: `TickerState`, `PollJob`, `ProcessJob`, `start_polling`, `poll_job`, `apply_poll`, `start_headers`.
  - `launch.rs`: `spawn_spec`, `new_tab`, `start_session_with`, `open_session_tab`, `split`, `starting`.
  - `closing.rs`: closing tabs and panes, unsaved edits, `forget_terminal`.
  - `cards.rs`: opening, answering and putting aside cards, deliveries.
  - `files.rs`: file, diff and document tabs, `file_event`.
  - `browser.rs`: browser panels.
  - `windows.rs`: `sync_windows`, detaching, dragging, drop targets, focus.
- Fields that a submodule needs become `pub(super)`, nothing wider. Unit tests move with what they test.
- Done when: `git diff --color-moved` shows moves only, `terminal_area.rs` is under 900 lines, and the test count is the same as before.

Decisions (44.1):
- Shared types (`DropTarget`, `DragSource`, `AreaEvent`, `DocTarget`, `AreaSummary`), `new_shell`, `doc_target` and the plain accessors stay in `terminal_area.rs`.
- No `TerminalArea` field is widened: submodules already see the private ones. Only items another module calls became `pub(super)`.
- Each submodule opens with `use super::*;`, so the moved code is unchanged.

## 44.2 Split Settings and the card panel, add the keys (builder)
- Files: `crates/app/src/settings_view.rs` and new `settings_view/`, `crates/app/src/cards_panel.rs` and new `cards_panel/`, `crates/core/src/settings.rs`, `docs/FORMATS.md`.
- Settings view: `settings_view.rs` keeps the view, `save` and errors. Each group of rows moves to `settings_view/sections/<name>.rs` with one `render` and one `apply` function: `general`, `claude`, `terminal`, `notifications`, `tickets`, `reviewer`. Empty sections, not shown yet, for `accounts`, `layout`, `shortcuts`, `status_bar`, `tokens`, `ghosts`, `retro`, `phone`. It looks as it does today.
- Card panel: `cards_panel.rs` keeps the panel, its views and keys; `cards_panel/card.rs` draws a card, `cards_panel/evidence.rs` the evidence, `cards_panel/answer.rs` the text box and buttons.
- Settings keys, all optional, unknown values kept and read as the default:

| Key | Default | Used by |
| --- | --- | --- |
| `theme` = `system`, `light`, `dark` | `system` | 49.1 |
| `shell` | empty: the system's | 49.1 |
| `status_bar_hidden` (list) | empty | 49.1 |
| `[shortcuts]` (action = keys) | empty | 49.2 |
| `[panel_sides]` `sessions`, `tickets`, `diff`, `todo`, `ghosts` | left, left, as today, right, right | 50 |
| `[[accounts]]` `id`, `name`, `colour`, `dir` | empty: the one of `~/.claude` | 51 |
| `pinned_folders`, `[folder_accounts]` | empty | 52.1 |
| `trim_output`, `trim_output_chars` | `true`, 8000 | 55.1 |
| `fresh_suggest_tokens`, `[fresh_suggest_models]` | 200000, empty | 55.2 |
| `[models]` `search`, `run`, `build`, `review`, `hard`, `retro` | haiku, haiku, sonnet, sonnet, opus, haiku | 56.1 |
| `[ghosts]` `on`, `max_running`, `stop_at_percent` | `false`, 2, 80 | 58, 59 |
| `[[repos]]` `path`, `merge` (`stop`, `when_green`), `method` (`merge`, `squash`), `one_pr`, `mcp_servers` | `stop`, `merge`, `false`, empty | 58, 59 |
| `[retro]` `on`, `outside`, `times`, `sessions`, `days`, `min_tokens` | `false`, `false`, 3, 2, 30, 200000 | 61, 62 |
| `[phone]` `on`, `port`, `keep_awake` | `false`, 0 (picked once and kept), `true` | 63, 64 |

- Check first: how `diff` is placed today, so that its default side keeps it there.
- Tests: an old file loads to these defaults and saves without them; every key makes a round trip; unknown keys stay; a value out of range is reported by name.
- Done when: the Settings screenshots are unchanged, and `FORMATS.md` lists every key.

### 44.2 Decisions
- Check first: today the order is Session bar, Tickets, terminals, Todo, diff, so `diff`, `todo` and `ghosts` default to right.
- `[[repos]]` also has `name` (57.1 and ADR-0020 map a Ticket's `repo` name to a folder); a blank name means the folder's.
- `[phone]` also has `notify_off` (64.2, a switch per notification kind) and `ntfy` (64.2's fallback).
- An unusable value (unknown, wrong type, out of range) reads as the default, is kept, and is reported by `validate_settings`, which the Settings page's Save does not block on. Added keys at their default are not written.
- Ranges: `trim_output_chars` 1000 to 1000000; `fresh_suggest_tokens` and per model 10000 to 10000000; `max_running` 1 to 8; `stop_at_percent` 1 to 100; `times`, `sessions` 1 to 1000; `days` 1 to 3650.
- Until 48.1, each section's rows carry their place in the one column, so the page looks as before.
