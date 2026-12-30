# Code map

Where things live, so you search less. Rules and crate boundaries: [CLAUDE.md](../CLAUDE.md). Design: [PLAN.md](PLAN.md). Terms: [GLOSSARY.md](../GLOSSARY.md). Formats: [FORMATS.md](FORMATS.md), CLI: [CLI.md](CLI.md). Update this file when you move or rename something it names.

Paths are under `crates/` unless they start with `docs/` or `.`.

## Crates

| Directory | Package | Binary |
|---|---|---|
| `core` | `kiln-core` | library |
| `app-model` | `kiln-app-model` | library |
| `app` | `kiln-app` | `kiln-desktop` (also `app/src/bin/kiln-launcher.rs`) |
| `cli` | `kiln-cli` | `kiln` |
| `hook` | `kiln-hook` | `kiln-hook` |

## core/src

- `workspace`, `settings`, `dirs`, `validate`, `error`, `instance`: Workspace marker, `settings.toml`, data dirs, checks, one Kiln per data folder.
- `ticket/`, `workdoc`, `attach`, `result`, `todo`, `ticket_prefs`, `timeline`, `drift`: Tickets and what hangs off them.
- `index/`, `search`, `quickopen`: derived SQLite index, past-Session search, file finder.
- `session/` (`launch`, `typed`, `statusline`), `kit`, `primer`, `accounts`, `fresh`: starting and describing Sessions.
- `events`, `activity`, `digest`, `checks`, `warnings`, `attention`, `live`, `clock`, `idle`, `notify`, `limit_alert`, `work`: the event log and what is read from it.
- `terminal/`, `layout`, `windows`, `restore`, `recovery`, `processes`, `proc`: terminals, panes and tabs, restoring.
- `cards`, `decide`, `pr_card`, `proposals`, `scripts`: Cards and the things put on them.
- `git/`, `gitinfo`, `github`, `repos`, `folders/`: snapshots, diffs, pull requests, repositories per terminal.
- `review/`: reviewer runs (`run`, `exec`, `extract`) and delivery of answers into a Session (`deliver`).
- `ghost/`: `director` (the loop), `queue`, `stage`, `run` (one step), `merge`, `pr`, `mod` (what a Ghost is given).
- `usage`, `ticket_usage`, `savings`, `trim_rules`: tokens, cost, records.
- `retro/`: looking back at finished work.
- `browser`, `cdp/`, `page_shots`, `pasted`, `md`, `textfile`, `pathref`, `shellcmd`, `shell_path`, `shortcuts`, `ui_state`, `recent_folders`: supporting pieces.

## app/src

- `main`, `app`, `first_run`, `background`, `frame`, `window_state`: startup, root view `AppView`, windows.
- `terminal_area` + `terminal_area/`: the hub. `launch`, `poll`, `cards`, `closing`, `restoring`, `windows`, `files`, `browser`, `keymap`.
- `terminal_view`, `terminal_window`, `session_bar`, `start_box`, `restore_bar`, `find_bar`, `waiting`: around the terminals.
- `ticker`, `checks_panel`, `processes_panel`, `usage_panel`, `usage_line`: the status bar and what grows out of it.
- `cards_panel` + `cards_panel/`, `live_card`, `retro_view`, `page_shots_view`: the card panel.
- `sidebar`, `timeline_view`, `todo_panel`, `plan_panel`: Tickets, todo and plan.
- `diff_sidebar`, `diff_view`, `doc_view`, `file_view`, `image_view`, `markdown`, `webview`, `browser_panel`, `quick_open`, `search_panel`, `activity_feed`: documents, diffs, feeds.
- `settings_view` + `settings_view/`, `accounts_model`: Settings.
- `phone/`: `server`, `api`, `events`, `pair`, `redact`, `tailscale`.
- `phone/web/`: the page a paired phone loads (HTML, CSS, JS, manifest), tested by `phone/web_tests.rs`.
- `graph_tree`: the Tree view of Tickets in the Ghosts panel, built from `core/src/graph.rs`.
- `notifications`, `notifier`, `sound`, `idle_alert`, `awake`, `close_prompt`: getting the user's attention, staying up.
- `ui`, `tokens`, `motion`, `toolbar`, `assets`: shared helpers.
- `e2e` + `e2e/`, `smoke/`: tests (below).

## app-model/src

- `tickets_model`, `status_bar_model`, `warnings_model`, `panel_sides`, `chips`, `diff_poll`, `result_view`, `cards_model`, `ghosts_model`, `plan_model`, `console`, `wide_view`, `ticker_model`, `terminal_header`, `writes`: pure models, re-exported in `app`'s `main`.

## cli/src and hook/src

- `cli/src/main.rs` dispatches; one file per command group (`tickets`, `sessions`, `cards`, `decide`, `propose`, `ghost`, `todo`, `usage`, `review`, `git`, `search`, `timeline`, `activity`, `scripts`, `retro`).
- `hook/src/main.rs` (hook events to spool files), `statusline.rs`, `trim.rs` (also compiles `core/src/trim_rules.rs`), `json.rs`.

## Where to hook in

### Writes and card actions

- `app-model/src/writes.rs`: `Writes::begin` gives a `Turn`, `finish` closes it, `drain` waits on quit. Every Ticket and card write goes through one; never write on the UI thread.
- Owners: `AppView` (`app/src/app.rs`), `Sidebar` (`app/src/sidebar.rs`), `TerminalArea` (card writes, see `saving_cards`).
- `app/src/terminal_area/cards.rs`: `open_card`, `answer_card_option`, `answer_pr_card`, `put_card_aside`, `change_todo`. `answer_card_telling`, `answer_pr_telling` and `put_card_aside_telling` report back to a caller such as the phone.
- Card storage: `CardStore` in `core/src/cards.rs`. Card UI: `app/src/cards_panel/card.rs`, `answer.rs`, `pr.rs`, `proposal.rs`, `evidence.rs`; ordering and wording: `app-model/src/cards_model/{panel,view,pr,answers}.rs`.

### TerminalArea, Sessions, pasting

- `TerminalArea` (`app/src/terminal_area.rs`) owns layout, cards, polls and outlives the windows. Its events are `AreaEvent`.
- Terminals: `TerminalService` and `TerminalHandle` (`core/src/terminal/mod.rs`).
- Folding Claude's full output (ADR-0034): parts, pane rows and what is open in `core/src/terminal/fold.rs`, the box of a long opened part (and opening the part of a Find hit) in `fold_box.rs`; a pane row to screen line without folding is `row_map.rs`.
- Start a Session: `start_session`, `start_session_with`, `spawn_session` (`app/src/terminal_area/launch.rs`), then `prepare_session` and `start_session` (`core/src/session/launch.rs`).
- Paste into a Session: `TerminalHandle::paste`. A card answer is queued in `DeliveryStore` and sent by `Pump` (`core/src/review/deliver.rs`), driven by `pump_deliveries`; `type_into_claude` types a line directly. `decide` in `deliver.rs` says when it is safe.
- Background poll: `start_polling`, `apply_poll` (`app/src/terminal_area/poll.rs`).

### Ghosts

- Logic: `Director::tick`, `request_stop` (`core/src/ghost/director.rs`), `run_step` (`core/src/ghost/run.rs`), `decide` (`core/src/ghost/merge.rs`). CLI: `cli/src/ghost.rs`.
- App side: `app/src/terminal_area/ghosts.rs` (director thread; `start_ghost`, `stop_ghost`, `Snapshot` taken in by `take_ghosts`), `app-model/src/ghosts_model.rs` (`rows`), `app/src/ghosts_panel.rs` (`GhostsPanel`), `app/src/e2e/ghosts.rs`.

### Status bar and Settings

- Status bar view: `Ticker` (`app/src/ticker.rs`); which chips: `app-model/src/ticker_model.rs`; usage text and hideable items: `app-model/src/status_bar_model.rs` (`ITEMS`, `is_shown`).
- Settings value: `Settings` (`core/src/settings.rs`). Row: a `Setting` with a `Control` in the section file under `app/src/settings_view/sections/`; `app/src/settings_view/registry.rs` collects `SECTIONS`. Documented in `docs/FORMATS.md`.

### Usage and records

- Claude's limits and cost: `hook/src/statusline.rs` to `core/src/usage/limits.rs`. Transcript tokens: `UsageStore` (`core/src/usage.rs`).
- Lasting per-Session and per-Ticket records: `UsageCounter::record_due` and `record_running` (`core/src/ticket_usage.rs`), called from `terminal_area/poll.rs`; Ghost stages use `record_stages`.
- Event log: `append_line`, `read_log`, `Tail` (`core/src/events.rs`).

### Phone

- `Hub` (`app/src/phone/mod.rs`), `Server::start` (`app/src/phone/server.rs`), routes in `handle` (`app/src/phone/api.rs`). An action runs on the UI thread through `act`, calling the same `TerminalArea` function the app uses. Anything sent out passes the checks in `api.rs` and `redact.rs`.

### Quit, background, awake, notifications

- Closing the main window keeps the area: `keep_area`, `take_area`, `register`, `quit`, `quit_now` (`app/src/background.rs`).
- Ask before closing busy work: `app/src/close_prompt.rs`, `confirm_quit` (`app/src/app.rs`, `app/src/terminal_area/closing.rs`). Busy is `Work` (`core/src/work.rs`).
- Keep awake: `Awake::update` (`app/src/awake.rs`).
- Notifications: `session_signals`, `decision_signals`, `send_notice` (`app/src/notifications.rs`); when and what: `core/src/notify.rs`; platform: `app/src/notifier.rs`.

### Panels, start box, Session bar

- Panel widths: `AppView::columns` (`app/src/app.rs`), `arrange` (`app-model/src/panel_sides.rs`), `panel_order` (`core/src/ui_state.rs`).
- Start box: `StartBox` (`app/src/start_box.rs`); its events are handled by `SessionBar`.
- Session bar: `SessionBar` (`app/src/session_bar.rs`).
- Ghosts button: id `toggle-ghosts` (`app/src/top_bar.rs`); `AppView::set_ghosts_open` (`app/src/app.rs`).
- Result cards: handed in by `hand_in` (`core/src/result.rs`), stored as `ResultRecord` (`core/src/result_record.rs`), saved pages in `core/src/result_page.rs`; view model `app-model/src/result_view.rs`, drawing `app/src/cards_panel/result.rs`, wide view `app-model/src/wide_view.rs`, picture viewer `app/src/cards_panel/viewer.rs`.

## Tests

Commands are in [CLAUDE.md](../CLAUDE.md#commands-workspace-root-workspace-created-in-21). Narrow them with `-p <package>`, e.g. `cargo nextest run -p kiln-app e2e`. CI settings: `.config/nextest.toml`, `.github/workflows/ci.yml`, [CI.md](CI.md).

- Headless e2e: `app/src/e2e.rs` (`Harness`: `wait_for`, `press`, `type_text`, `screenshot`, `open_workspace`), one file per area in `app/src/e2e/`. Baselines in `crates/app/e2e/<os>/`, output in `target/e2e/out/`, `KILN_E2E_BLESS=1` writes baselines.
- Fake agents: `fake_claude` (`app/src/e2e/sessions.rs`); `agent_child` and `stream_child` (`app/src/smoke/children.rs`, run as `--smoke-agent`, `--smoke-stream`); `fake_agent` (`hook/tests/session.rs`); fake reviewer `core/src/review/fake.rs` (`--smoke-reviewer`); fake browser `core/src/cdp/fake.rs`.
- Core integration tests: `core/tests/`, shared helpers in `core/tests/common/mod.rs` (`ticket_text`). CLI tests: `cli/tests/`.
- Unit tests sit beside the code (`mod tests` or a `tests.rs` file).
