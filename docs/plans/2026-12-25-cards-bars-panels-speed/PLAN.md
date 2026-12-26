# Cards, bars, panels, Ghosts and speed plan

**Goal:** Fix the open minors, make CI and agents cheaper, and rebuild cards, bars, side panels and Ghosts as the owner asked.
**Spec:** SPEC.md. Executors read their requirement and the decisions their sub-plan names.
**Architecture:** Rules and records live in `core`, tested without a window; `app` draws them; `cli` hands results in. Two new `app` modules, `top_bar.rs` and `bar_menu.rs`, take work out of `app.rs` and `ticker.rs`.
**Tech stack:** Rust 1.100.1, GPUI 0.3.0, nextest, the e2e harness in `crates/app/src/e2e.rs`, plain JavaScript for the phone page.
**Execution:** `/dictator` (lean). One worktree and one local commit per sub-plan, merged into the run branch `run/2026-12-25-cards-bars`, one draft pull request to main, which only the owner merges. The run branch starts from this plan's branch.
**Review Focus:** none (lean); such cases are in each sub-plan's Tests.

## Design

- **Placement:** records and rules in `core` (`result_record.rs` new, `result.rs`, `cards.rs`, `accounts.rs`, `usage.rs`, `ui_state.rs`, `ghost/`); views in `app`; the command in `cli/src/result.rs`.
- **Model:** a card gains an optional `result`. Settings gain six keys, all made in SP-18, so later sub-plans do not meet in `settings.rs`. Widths belong to `ui.json`, version 6.
- **Data flow:** agent, `kiln result`, check, lock, `cards.jsonl`; pictures to the Workspace; at Session end `result::raise` adds the facts; the app reads the log and draws. Settings changes go through `AppView::settings_saved`, whoever makes them.
- **Concurrency:** files, git and usage are read off the UI thread, as now. Every read-then-append on `cards.jsonl` holds `decide::lock`.
- **Saving:** one appended line per change; an older Kiln skips lines it does not know. Settings and `ui.json` are written atomically. A failed picture copy refuses the whole result.
- **Test layers:** rules as unit tests in `core` and the model files; behaviour in `app/src/e2e/`; looks through screenshots in CI on macOS and Linux and by the owner.
- **Rejected:** a separate store for results. It would need its own lock, joins and phone path, and older versions would show nothing.

## Global Constraints

- CLAUDE.md of the checkout applies: crate directions, glossary words, no code comments, tests never touch real user data, GUI smoke only in CI.
- Every UI change follows docs/UI.md, reduced motion included, and is reachable by keyboard with a screen-reader name.
- A changed format, command or look updates docs/FORMATS.md, docs/CLI.md or docs/UI.md in the same sub-plan. Older files keep loading.
- No test, platform or CI job is dropped. No personal details, no paths of this PC and none of the private pictures in the repository.
- A minor's fix starts with a test that fails, or its report says why there is none.
- Every report ends with the Issues block of decision 020: what blocked or slowed you, CI and build ideas, what was hard to find, what you rebuilt by hand. A report without it is sent back.
- Local cargo runs at BelowNormal priority with 4 jobs.

## Gates

```
build:  cargo build --workspace -j 4
test:   cargo nextest run --workspace -j 4        one crate: -p kiln-core | kiln-app | kiln-cli
lint:   cargo clippy --workspace --all-targets -j 4 -- -D warnings
format: cargo fmt --all --check
```
A sub-plan runs its crate's tests, lint and format. The full set runs once per merged batch.

## Order

Numbers are priority when agents are scarce: minors 01 to 14 (serious ones first: 02, 03, 04, 06, 10, 14), speed 15 to 17, then the rest. Everything without an open dependency may run in parallel. The dependencies keep one writer at a time on `app.rs` (19, 20, 23, 25, 28), `ticker.rs` (20, 24, 25, 26), `cards_panel/` (19, 41 to 45), `ghosts_panel.rs` (04, 28, 36) and `usage_panel.rs` (20, 32). A one-line edit outside this order (SP-26 and SP-43) is merged by hand. Decision 037 waits for the owner; its default is built until they answer.

## Sub-plans

| ID | Title | Kind | Model | Depends on |
|---|---|---|---|---|
| SP-01 | Planning rules, Issues block, glossary, speed page in docs/ | docs | sonnet | - |
| SP-02 | Ghost pull requests: rows 29 to 34 | code | sonnet | - |
| SP-03 | Ghost runs kept per Workspace: row 65 | code | sonnet | SP-02 |
| SP-04 | Ghost state in the app: rows 66, 68 to 71, 74 | code | sonnet | SP-03 |
| SP-05 | `kiln ghost start` beside the app, token counts: rows 35, 36, 67 | code | sonnet | SP-04 |
| SP-06 | What reaches the phone: rows 54, 55, 58, 61 | code | sonnet | - |
| SP-07 | Phone starts, log and streams: rows 57, 59, 62, 63, 73 | code | sonnet | SP-06 |
| SP-08 | Push and pairing: rows 10, 12 to 15, 60 | code | sonnet | - |
| SP-09 | Phone page: rows 81 to 83, 85 | code | sonnet | SP-07 |
| SP-10 | Shells under their own account: rows 24, 47 | code | sonnet | - |
| SP-11 | Graph view: rows 1 to 7 | code | sonnet | - |
| SP-12 | Ticket tree: rows 75, 77 to 80 | code | sonnet | SP-11 |
| SP-13 | Continue fresh: rows 48, 50, 52, 53 | code | sonnet | - |
| SP-14 | Savings report: rows 41 to 46 | code | sonnet | - |
| SP-15 | CI at 240 s: macOS shards, Windows jobs, row 19 | config | sonnet | - |
| SP-16 | Slow and flaky tests: rows 17, 18 | code | sonnet | - |
| SP-17 | rtk measured against Kiln's trimming | docs | sonnet | SP-01 |
| SP-18 | All new settings keys | code | haiku | - |
| SP-19 | Catch up removed | code | sonnet | SP-18 |
| SP-20 | One function for account names | code | sonnet | SP-18, SP-19 |
| SP-21 | Session bar marks, and the ways to open the box | code | sonnet | - |
| SP-22 | The new start box | code | sonnet | SP-10, SP-20, SP-21 |
| SP-23 | Top bar module: order, hiding, Ghosts mark | code | sonnet | SP-19, SP-20 |
| SP-24 | One card button: also rows 39, 49, 51 | code | sonnet | SP-13, SP-19, SP-20 |
| SP-25 | Status bar size and wider limit bars | code | sonnet | SP-23, SP-24 |
| SP-26 | Right-click menus on both bars | code | sonnet | SP-23, SP-25 |
| SP-27 | Panel widths: rules and saving | code | sonnet | - |
| SP-28 | Panel widths in the window | code | sonnet | SP-04, SP-23, SP-25, SP-27 |
| SP-29 | Diff stays in its panel, wrap | code | sonnet | SP-28 |
| SP-30 | Jump to the bottom of a terminal | code | sonnet | - |
| SP-31 | Usage per repository and Ticket: also rows 38, 40 | code | sonnet | - |
| SP-32 | The new usage panel | code | sonnet | SP-20, SP-31 |
| SP-33 | Ghosts load the user's setup and run with committed hooks | code | sonnet | SP-05 |
| SP-34 | A yes on a parent covers its tree | code | sonnet | SP-05 |
| SP-35 | Settings says which agent is used | code | sonnet | SP-19, SP-33 |
| SP-36 | Ghosts switch and model selectors in the panel | code | sonnet | SP-18, SP-28 |
| SP-37 | Result record, checks and pictures | code | sonnet | - |
| SP-38 | `kiln result`, Primer and Ghost skill | code | sonnet | SP-33, SP-37 |
| SP-39 | Result cards: place, join, facts | code | sonnet | SP-18, SP-38 |
| SP-40 | One card per Ghost tree | code | sonnet | SP-34, SP-39 |
| SP-41 | Old decisions move to Passed | code | sonnet | SP-19, SP-37 |
| SP-42 | The result card in the panel | code | sonnet | SP-39, SP-41 |
| SP-43 | Wide view and pictures | code | sonnet | SP-42 |
| SP-44 | Save as page, page per tree | code | sonnet | SP-18, SP-40, SP-43 |
| SP-45 | Decision cards in the new look | code | sonnet | SP-44 |
| SP-46 | Result cards on the phone: row 56 | code | sonnet | SP-09, SP-42 |
| SP-47 | Repeated issues fixed, speed page, status | docs | sonnet | SP-01, SP-08, SP-12, SP-14, SP-15, SP-16, SP-17, SP-22, SP-26, SP-29, SP-30, SP-32, SP-35, SP-36, SP-45, SP-46 |

## Interfaces

Signatures that cross sub-plans. `core` unless marked.

```rust
// SP-18 settings.rs (serde defaults; TOML names equal the fields)
pub first_account_name: String;            // "" = none
pub top_bar: TopBar;                       // [top_bar] order: Vec<String>, hidden: Vec<String>
pub status_bar_text: u32;                  // 12, clamped 11..=18 on load
pub result_cards: bool;                    // true; SP-39 removes scratch_result_cards, then an unknown, kept key
pub tree_pages: bool;                      // false
// Models::default().review == "haiku"

// SP-20 accounts.rs
pub struct Profile { pub display_name: Option<String>, pub full_name: Option<String>, pub email: Option<String> }
pub fn read_profile(claude_json: &Path) -> Profile;          // missing or broken file: all None
pub struct AccountName { pub id: Option<String>, pub name: String, pub email: Option<String> }
pub fn account_names(settings: &Settings, status_email: &dyn Fn(Option<&str>) -> Option<String>,
                     profile: &dyn Fn(Option<&str>) -> Profile) -> Vec<AccountName>;  // first account first
// app: TerminalArea::account_names(&self) -> &[AccountName]; start_box::account_label takes the names, same callers

// SP-19 removes: PanelTarget::CatchUp, brief_panel.rs, core catchup/, cli catchup.rs, Settings::summary_command

// SP-23 app/src/top_bar.rs
pub enum TopItem { Search, Diff, Tickets, Todo, Ghosts, Mute, Settings }
pub const TOP_ITEMS: [(TopItem, &str, &str); 7];             // item, saved name, label
pub fn ordered(saved: &[String]) -> Vec<TopItem>;            // unknown names ignored, new ones at their default place
pub fn moved(order: &[TopItem], item: TopItem, to: usize) -> Vec<TopItem>;
// app.rs: AppView::change_settings(&mut self, f: impl FnOnce(&mut Settings), window, cx)

// SP-25 app/src/ticker.rs
pub fn strip_height(text: u32) -> f32;                       // 32 * text / 12
pub fn meter_width(text: u32) -> f32;                        // 72 * text / 12

// SP-26 app/src/bar_menu.rs
pub enum BarItem { Top(TopItem), Status(&'static str) }
pub fn entries(item: Option<BarItem>, top: bool, settings: &Settings) -> Vec<MenuEntry>;

// SP-27 app/src/panel_sides.rs and ui_state.rs
pub struct Share { pub width: f32, pub had: f32 }
pub fn limit(window: f32, bar: f32, panels: usize) -> f32;
pub fn fits(window: f32, bar: f32, open: usize) -> usize;
pub fn opened(open: &[(Panel, Share)], new: Panel, saved: f32, limit: f32) -> Vec<(Panel, Share)>;
pub fn closed(open: &[(Panel, Share)], gone: Panel) -> Vec<(Panel, Share)>;
pub fn dragged(open: &[(Panel, Share)], panel: Panel, neighbour: Option<Panel>, to: f32, limit: f32) -> Vec<(Panel, Share)>;
pub fn drawn(open: &[(Panel, Share)], limit: f32) -> Vec<(Panel, f32)>;   // scaled down, saved widths untouched
pub struct PanelWidths(pub BTreeMap<String, (f32, f32)>);    // ui.json "panel_widths": name -> [width, had]
pub fn load_diff_wrap(dirs: &Dirs) -> bool; pub fn save_diff_wrap(dirs: &Dirs, wrap: bool) -> Result<()>;

// SP-31 usage_groups.rs
pub struct GroupUse { pub label: String, pub today: Tokens, pub week: Tokens, pub cost_today: Option<u64>, pub cost_week: Option<u64> }
pub fn by_repository(report: &UsageReport, sessions: &[SessionRecord], repo_of: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<GroupUse>;
pub fn by_parent_ticket(report: &UsageReport, sessions: &[SessionRecord], tickets: &[IndexedTicket]) -> Vec<GroupUse>;

// SP-33 ghost/stage.rs
pub hook_change: Option<String>;                             // field of Run, serde default

// SP-34 ticket/agent_ready.rs
pub(crate) fn allowed_by(dirs: &Dirs, ws: &Workspace, index: &Index, ticket: &Ticket, repos: &[Repo]) -> Option<TicketId>;

// SP-37 result_record.rs
pub struct ResultDraft { headline: String /* 80 chars */, outcome: Outcome /* done | partial | failed, default done */,
  ticket: Option<String>, added: Vec<String>, removed: Vec<String>, changed: Vec<String> /* 8 each, 120 chars */,
  numbers: Vec<Measure> /* 3 */, notes: Vec<String> /* 5, 200 chars */, pictures: Vec<PictureDraft>, parts: Vec<PartDraft> /* 20 */ }
pub struct Measure { pub label: String /* 24 */, pub before: Option<String>, pub after: String /* 16 each */ }
pub struct PictureDraft { path: Option<String>, before: Option<String>, after: Option<String>, caption: String /* 80 */ }
// PartDraft: the same fields without parts, with ticket or label
pub enum Picture { One { file: String, caption: String }, Pair { before: String, after: String, caption: String } }
pub struct ResultFacts { pub tickets: Vec<String>, pub sessions: Vec<String>, pub cost_micros: Option<u64>, pub prices: Option<String>,
  pub shared: bool, pub tokens: Option<u64>, pub secs: Option<u64>, pub files: Option<(usize, u64, u64)>, pub checks: Option<(u64, u64)> /* passed, failed */ }
pub enum PartState { Failed, Open, Done }                    // this order is the drawing order
pub struct Part { pub ticket: Option<String>, pub label: Option<String>, pub state: PartState, pub content: Content, pub facts: ResultFacts }
pub struct Content { pub headline: String, pub outcome: Outcome, pub added: Vec<String>, pub removed: Vec<String>, pub changed: Vec<String>,
  pub numbers: Vec<Measure>, pub notes: Vec<String>, pub pictures: Vec<Picture> }
pub struct ResultRecord { pub content: Content, pub parts: Vec<Part>, pub facts: ResultFacts, pub tree: Option<TreeState> }
pub struct TreeState { pub total: usize, pub finished: usize, pub failed: usize, pub ended: bool, pub stopped: bool }
pub fn check(draft: &ResultDraft, base: &Path, roots: &[PathBuf], known: &dyn Fn(&str) -> bool) -> std::result::Result<CheckedResult, Vec<String>>;
pub fn copy_pictures(ws: &Workspace, card: &str, checked: &CheckedResult) -> Result<ResultRecord>;
// cards.rs: Card.result: Option<ResultRecord>; CardStore::append_result(&self, card: &Card) writes "card_result"

// SP-38 result.rs
pub fn hand_in(store: &CardStore, ws: &Workspace, index: &Index, session: &SessionRecord, draft: &ResultDraft, base: &Path, write: bool) -> Result<HandIn>;
pub enum HandIn { Refused(Vec<String>), Valid, Written(Vec<Card>) }

// SP-39 result.rs
pub fn home(index: &Index, tickets: &[TicketId]) -> Vec<(Option<TicketId>, Vec<TicketId>)>;  // one entry per card
// SP-40 cards.rs
pub fn counts(card: &Card) -> bool;                          // open and asks for a look in the inbox

// SP-41 cards.rs
pub const PASSED: &str = "passed";                           // card_resolved option, text = the agent's answer, "reason"
pub enum PassedReason { SessionEnded, TicketClosed }
pub fn pass_old(store: &CardStore, sessions: &[SessionRecord], closed: &dyn Fn(&str) -> bool, restorable: &dyn Fn(&str) -> bool, now: OffsetDateTime) -> Result<usize>;

// SP-42 app/src/result_view.rs
pub enum BoxKind { Pictures, Changed, Numbers, Notes, Parts, Cost, Checks }
pub struct ResultView { pub boxes: Vec<BoxKind>, pub quiet_facts: Option<String>, /* texts ready to draw */ }
pub fn result_view(card: &Card, now: OffsetDateTime) -> ResultView;
// result_record.rs (core)
pub fn picture_path(workspace: &Path, file: &str) -> Option<PathBuf>;   // <ws>/.kiln/cards/<file>; None for anything but "<card>/<name>"

// SP-44 result_page.rs
pub fn html(card: &Card, ws: &Workspace) -> String;
```
