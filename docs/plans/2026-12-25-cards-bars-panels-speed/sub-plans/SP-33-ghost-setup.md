---
id: SP-33
title: Ghosts load the user's setup and run with committed hooks
kind: code
repo: kiln
model: sonnet
depends_on: [SP-05]
base_sha:
status: done
---
## Goal
A Ghost step loads what a normal Session loads, runs in repositories with committed hooks, and records that a run changed a hook or a `.claude` settings file.

## Read first
Read only these sections. SPEC R-G1 and R-G2; decisions 001, 006 and 037; `docs/adr/0028-ghosts-like-sessions.md`.
- `crates/core/src/ghost/mod.rs:L215-327`
> /// The user's `settings.json`. Only a missing file is empty: what cannot be read may hold `deny`
- `crates/core/src/ghost/mod.rs:L359-460`
> /// Why no step may run in `worktree`: what Claude Code loads from its `.claude` folder is not what
- `crates/core/src/ghost/mod.rs:L612-717`
> /// The `claudeMdExcludes` of a step: every instruction file above the worktree. Claude Code takes
- `crates/core/src/ghost/run.rs:L53-61`
>     }
- `crates/core/src/ghost/run.rs:L370-416`
> pub fn step_args(
- `crates/core/src/ghost/run.rs:L1045-1070`
>     let first = step.first_account.as_ref();
- `crates/core/src/ghost/take.rs:L199-207`
> /// Why no conversation may be opened in `worktree`: the same reasons no step would run there.
- `crates/core/src/ghost/director.rs:L1085-1137`
>     fn ended(&mut self, ticket: &str, done: Done, quitting: bool) -> Result<()> {
- Pattern: `crates/core/tests/ghost.rs:L475-500`, and `a_step_runs_only_on_the_committed_claude_folder` there.
> #[test]

## Files
- Modify: `crates/core/src/ghost/mod.rs`, `crates/core/src/ghost/run.rs`, `crates/core/src/ghost/take.rs`, `crates/core/src/ghost/stage.rs`, `crates/core/src/ghost/director.rs`
- Test: `crates/core/tests/ghost.rs`, `crates/core/tests/ghost_director.rs`
- Docs: `docs/adr/0021-ghost-sessions.md`, `docs/phases/57-ghost-runs.md`, `docs/phases/58-ghost-director.md`, `MANUAL-CHECKS.md`

## Interfaces
Consumes: nothing from SP-02 to SP-05 beyond the merged code.
Produces (PLAN.md Interfaces; SP-40 reads it):
```rust
// SP-33 ghost/stage.rs
pub hook_change: Option<String>;                             // field of Run, serde default
```
The value is the changed hook or settings files, relative to the worktree, joined by ", "; `None` when none differ.
Private:
```rust
pub(crate) enum ClaudeFiles { AsCommitted, Changed { hooks: Vec<String> }, Unsafe(String) }
pub(crate) fn claude_files_changed(dirs: &Dirs, worktree: &Path) -> Result<ClaudeFiles>;
pub(crate) fn settings_json(hook: &Path, worktree: &Path, account_folder: Option<&Path>,
    first: Option<&accounts::First>) -> Result<String>;
fn memory_excludes(worktree: &Path, account_folder: &Path) -> Vec<String>;
```
`hooks` holds `.claude/settings.json`, `.claude/settings.local.json`, and any skill or command file whose frontmatter has hooks now or had at the branch's start, also nested ones.

## Tests
In `crates/core/tests/ghost.rs` unless said.
- `a_done_step_is_a_ghost_session_that_never_skips_permissions` (R-G1), extended: the arguments hold `--setting-sources user,project,local` and `--permission-mode auto`.
- `committed_hooks_in_settings_or_a_skill_run_without_a_card` (R-G2): committed `.claude/settings.json` with a `PreToolUse` hook and a committed skill with `hooks` frontmatter; the outcome is `Done`, 0 cards.
- `a_changed_claude_folder_is_not_loaded_but_the_step_runs` (R-G2): `.claude/settings.json` changed after the branch's start; outcome `Done`, arguments hold `--setting-sources user`.
- `a_run_that_changes_a_hook_says_so` (R-G2), director tests: the builder commits a hook into `.claude/settings.json`; after the step `run.hook_change == Some(".claude/settings.json".into())`, and the run has no card.
- `the_step_settings_repeat_nothing_of_the_user_source` (R-G1): user settings with `env`, `sandbox`, `autoMode`, `apiKeyHelper`, `permissions.deny` and `ask`; the `--settings` file has none of the four keys, no `ask`, and its `deny` holds only Kiln's `Edit(.../.claude/...)` rules.
- `the_users_own_memory_is_not_excluded` (R-G1): no `claudeMdExcludes` entry equals `<account folder>/CLAUDE.md` or `<account folder>/rules/**`, while `<worktree parent>/CLAUDE.md` is listed.
- `a_takeover_is_refused_for_changed_claude_files_not_for_committed_hooks` (R-G2): `takeover_refusal` is `None` with committed hooks, `Some` after a change.

## Steps
- [ ] Change and write the tests; see them fail. `login_variables_go_to_the_process_and_never_to_disk`, `copied_rules_and_sandbox_paths_keep_their_meaning` and the refusal tests of hooks expect the old behaviour: rewrite or remove them.
- [ ] `step_args` takes the sources: `user,project,local`, or `user` when the check says `Changed`.
- [ ] Remove `committed_hooks` and its refusal in `run_step` and `takeover_refusal`. `run_step` still refuses `Unsafe` (a link, an unreadable file, a worktree Kiln has no record of that holds `.claude` files). `takeover_refusal` also refuses `Changed`.
- [ ] `settings_json` holds Kiln's hooks, `claudeMdExcludes` and Kiln's `deny` rules only: the user source brings the rest, so drop the copying and its helpers. It still fails on a user `settings.json` that cannot be read, since its `deny` rules would be lost.
- [ ] `memory_excludes` leaves out the account folder's `CLAUDE.md`, `AGENTS.md` and `rules/**`.
- [ ] Add `Agent` to the Build and Fix tools so the user's agents can be used; Review stays. `--strict-mcp-config` stays.
- [ ] Director: after each step set `hook_change` from the check.
- [ ] Docs: ADR-0021 and Phases 57 and 58 say what changed, citing ADR-0028, and record the known limit that a hook runs outside auto mode's checks, so a Ghost could edit a script a hook runs. `MANUAL-CHECKS.md`: one real Ghost run uses a personal skill and a personal hook.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
Showing `hook_change` on a card (SP-40), naming the agent in Settings (SP-35), who may start (SP-34).

## Stop and report when
Standard.
