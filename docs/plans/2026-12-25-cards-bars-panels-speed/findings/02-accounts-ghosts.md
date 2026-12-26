# Findings 02: accounts, Start box, Ghosts

## 1. Start box (Phase 52.1)

- The first account is named `Your own login`. **Evidence:** `crates/app/src/start_box.rs:L26`
> pub(crate) const FIRST_NAME: &str = "Your own login";

- The same text appears in the Settings accounts list. **Evidence:** `crates/app/src/settings_view/sections/accounts.rs:L509`
> let mut rows = vec![row(None, "Your own login", "", login(None), state(None))];

- An empty account name is shown as "New account". **Evidence:** `crates/app/src/start_box.rs:L31-33`
> pub(crate) fn account_name(account: &Account) -> String {
> match account.name.as_str() {
> "" => "New account".to_owned(),

## 2. Accounts (ADR-0019, Phase 51)

- An account's `name` is a plain `String`, not optional. **Evidence:** `crates/core/src/settings.rs:L130`
> pub name: String,

- An account's `dir` is optional. **Evidence:** `crates/core/src/settings.rs:L135`
> pub dir: Option<PathBuf>,

- The login status holds `logged_in` and `email`. **Evidence:** `crates/core/src/accounts.rs:L116-118`
> pub struct Status {
> pub logged_in: bool,
> pub email: Option<String>,

## 3. Ghosts (ADR-0021, Phases 57 to 59)

- Ghosts are switched on by `settings.ghosts.on`. **Evidence:** `crates/core/src/settings.rs:L224-225`
> pub struct Ghosts {
> pub on: bool,

- The Ghost model is `models.build` for Build and Fix jobs. **Evidence:** `crates/core/src/ghost/run.rs:L48-52`
> fn model(self, settings: &Settings) -> &str {
> match self {
> Self::Build | Self::Fix(_) => &settings.models.build,

- The Ghost model for Review is `models.review`. **Evidence:** `crates/core/src/ghost/run.rs:L51`
> Self::Review => &settings.models.review,

- The default for both `build` and `review` is `sonnet`. **Evidence:** `crates/core/src/settings.rs:L212-213`
> build: "sonnet".into(),
> review: "sonnet".into(),

- Build and Fix get the tools `Bash,Read,Edit,Write,Grep,Glob,Skill`. **Evidence:** `crates/core/src/ghost/run.rs:L57`
> Self::Build | Self::Fix(_) => "Bash,Read,Edit,Write,Grep,Glob,Skill",

- Review gets the same tools without Edit and Write. **Evidence:** `crates/core/src/ghost/run.rs:L58`
> Self::Review => "Bash,Read,Grep,Glob,Skill",

## 4. Ghost launch

- A Ghost step runs with `--setting-sources project,local`, so user settings are not loaded (C-010). Committed hooks are looked for in the Ghost's worktree (C-011). A repository with committed hooks gets no Ghost run today (C-012).

- The step arguments include the auto permission mode. **Evidence:** `crates/core/src/ghost/run.rs:L378-393`
> "-p",
> "--output-format",
> "stream-json",
> "--verbose",
> "--setting-sources",
> "project,local",
> "--permission-mode",
> "auto",

- Refused actions raise a `ghost_permission` card. **Evidence:** `crates/core/src/ghost/mod.rs:L31`
> pub const PERMISSION_META: &str = "ghost_permission";

- Stuck Ghosts raise a `ghost_stuck` card. **Evidence:** `crates/core/src/ghost/mod.rs:L33`
> pub const STUCK_META: &str = "ghost_stuck";

## Unverified

Where do a Ghost's hook settings come from? The doc comment on `step_args` says the `--settings` file is brought by the Session (`crates/core/src/ghost/run.rs`, doc comment on `step_args`); the path was not traced.

Does ADR-0021 give a reason for excluding user hooks, plugins, MCP and CLAUDE.md? Not checked in the ADR text.

Is a summary card or file written when a whole Ticket tree is finished by Ghosts? No such code was found by search of `crates/core/src/ghost/`, but it is not yet a settled fact.

Is a display name read from Claude's login? A search of `crates/` for `oauthAccount`, `displayName` and `emailAddress` found no match.

Where is an account's email shown, and is the Start box anchored to the bar's buttons? Not traced.
