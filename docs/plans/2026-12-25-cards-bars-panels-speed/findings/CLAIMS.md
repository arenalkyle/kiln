# Claims

### C-001 · confirmed
**Claim:** Unfolding a file in the Diff widens the panel up to 60% of the window.
**Needed by:** decision 013, SPEC R-P3
**Evidence:** `crates/app/src/app.rs:L525`
>             saved.max(UNFOLDED_WIDTH.min(self.window_width * 0.6))

### C-002 · confirmed
**Claim:** A side panel is at most 640 px wide.
**Needed by:** decision 013, SPEC R-P1
**Evidence:** `crates/core/src/ui_state.rs:L24`
> pub const SIDEBAR_MAX_WIDTH: f32 = 640.0;

### C-003 · confirmed
**Claim:** The terminal keeps at least 480 px.
**Needed by:** decision 013
**Evidence:** `crates/app/src/panel_sides.rs:L7`
> pub const TERMINAL_MIN: f32 = 480.0;

### C-004 · confirmed
**Claim:** The 5h and 7d bars are 36 px wide.
**Needed by:** decision 015, SPEC R-B6
**Evidence:** `crates/app/src/ticker.rs:L59`
> const METER_WIDTH: f32 = 36.0;

### C-005 · confirmed
**Claim:** The status bar has a Session item that opens the card panel.
**Needed by:** decision 015, SPEC R-B4
**Evidence:** `crates/app/src/ticker.rs:L586`
>                     p.toggle_session(session.clone(), STATUS_SESSION, None, window, pcx);

### C-006 · confirmed
**Claim:** The Ghosts button shows only while Ghosts are on, one runs or the panel is open.
**Needed by:** decision 012, SPEC R-G4
**Evidence:** `crates/app/src/app.rs:L1182`
>                 let ghosts_button = (self.settings.ghosts.on || running > 0 || self.ghosts_open)

### C-007 · confirmed
**Claim:** Changing the folder in the start box clears the picked account.
**Needed by:** decision 014, SPEC R-S5
**Evidence:** `crates/app/src/start_box.rs:L337-339`
>     fn select(&mut self, at: usize, cx: &mut Context<Self>) {
>         self.selected = at;
>         self.picked = None;

### C-008 · confirmed
**Claim:** Signing in copies the email into the account's name.
**Needed by:** decision 014, SPEC R-S3
**Evidence:** `crates/app/src/settings_view/sections/accounts.rs:L407`
>                         .clone_into(&mut account.name);

### C-009 · confirmed
**Claim:** The first account is called Your own login in the start box.
**Needed by:** decision 014, SPEC R-S3
**Evidence:** `crates/app/src/start_box.rs:L26`
> pub(crate) const FIRST_NAME: &str = "Your own login";

### C-010 · confirmed
**Claim:** A Ghost step loads only the project and local setting sources.
**Needed by:** decision 001, SPEC R-G1
**Evidence:** `crates/core/src/ghost/run.rs:L383`
>         "project,local",

### C-011 · confirmed
**Claim:** Kiln looks for committed hooks in a Ghost's worktree.
**Needed by:** decision 006, SPEC R-G2
**Evidence:** `crates/core/src/ghost/mod.rs:L430`
> pub(crate) fn committed_hooks(worktree: &Path) -> Option<String> {

### C-012 · confirmed
**Claim:** A repository with committed hooks gets no Ghost run today.
**Needed by:** decision 006, SPEC R-G2
**Evidence:** `docs/phases/58-ghost-director.md:L32`
> - A repository with committed Claude hooks gets no Ghost run (a card puts this to the user; this is the default until answered).

### C-013 · confirmed
**Claim:** A parent's label does not cover its sub-Tickets today.
**Needed by:** decision 023, SPEC R-G6
**Evidence:** `docs/phases/58-ghost-director.md:L36`
> - A sub-Ticket needs the user's own `agent-ready`; a parent's label does not cover it, and a parent with sub-Tickets is never a unit of work itself.

### C-014 · confirmed
**Claim:** The first request of a Ghost is 22,461 tokens with the user's settings and 14,449 without.
**Needed by:** decision 001
**Evidence:** `docs/phases/57-ghost-runs.md:L40`
> - First request: 22,461 tokens with the user's settings source, 14,449 with `--setting-sources project,local` (measured without the skill text, which adds about 400).

### C-015 · confirmed
**Claim:** The build and review models are settings, and hard is not used.
**Needed by:** decisions 011 and 024, SPEC R-G3
**Evidence:** `docs/FORMATS.md:L53`
> | `[models]` `search`, `run`, `build`, `review`, `hard`, `retro` | string, not blank | `"haiku"`, `"haiku"`, `"sonnet"`, `"sonnet"`, `"opus"`, `"haiku"` | Claude model for each job. `hard` is not used yet. |

### C-016 · confirmed
**Claim:** The card panel is 460 px wide.
**Needed by:** decision 007, SPEC R-C8
**Evidence:** `crates/app/src/cards_panel.rs:L104`
> pub const PANEL_WIDTH: f32 = 460.0;

### C-017 · confirmed
**Claim:** Before and after pairs of pages the Session's browser showed exist already.
**Needed by:** decision 008, SPEC R-C10
**Evidence:** `docs/UI.md:L127`
> **Pages** (`app/src/page_shots_view.rs`) is there only when a page the Session's browser showed has a before and after pair: per page the address, then **Before** and **After** side by side, small, with their times in UTC (the size too when one address has two). A click, or Enter, grows both in place to the card's width, one above the other, and another shrinks them. A page first seen after the change shows its latest picture and says so. No differences are marked. Pages fold after five.

### C-018 · confirmed
**Claim:** The macOS tests run in three shards on a ready pull request, none on a draft.
**Needed by:** decision 019, SPEC R-V2
**Evidence:** `.github/workflows/ci.yml:L142`
>           ${{ fromJSON(github.event.pull_request.draft && '[]' || '[

### C-019 · confirmed
**Claim:** A dependent sub-Ticket can run on a shared branch, so the 58.2 deadlock is fixed.
**Needed by:** decision 018
**Evidence:** `crates/core/src/ghost/queue.rs:L87`
>             Some(run) if sibling && run.repo == repo && carries(settings, run) => {

### C-020 · confirmed
**Claim:** Haiku works in auto mode with the flags of a Ghost step.
**Needed by:** decision 011, SPEC R-G3
**Evidence:** `claude -p ... --model haiku --permission-mode auto --permission-prompts none --setting-sources project,local --tools Bash`
```
init: permissionMode auto, model claude-haiku-5-5
result: success, is_error False, permission_denials []
```

### C-021 · confirmed
**Claim:** The latest ci run took 326 s, its macOS test jobs 299, 195 and 163 s.
**Needed by:** decision 019, SPEC R-V2
**Evidence:** `gh run view 51721934667 --json jobs,createdAt`
```
test (macos-latest, 2/3) 299
test (windows-latest) 232
test (macos-latest, 3/3) 195
test (macos-latest, 1/3) 163
wall 326
```

### C-022 · confirmed
**Claim:** Claude's config file has a display name, full name and email for the signed-in account.
**Needed by:** decision 014, SPEC R-S3
**Evidence:** `node: field names of oauthAccount in .claude.json`
```
emailAddress:string
displayName:string
fullName:string
```
