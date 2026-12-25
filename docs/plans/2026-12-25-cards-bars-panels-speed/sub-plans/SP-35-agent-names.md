---
id: SP-35
title: Settings says which agent is used
kind: code
repo: kiln
model: sonnet
depends_on: [SP-19, SP-33]
base_sha:
status: todo
---
## Goal
The Claude page of Settings says, for each of the Kit's four agents, whose definition is used and where it is.

## Read first
Read only these sections.
- SPEC.md R-G7 (grep it); decision 025.
- `crates/core/src/kit.rs` (L60-159) (`KitFor`, `taken_names`, `user_copy`) and `crates/core/src/kit.rs` (L221-277) (`write`).
- `crates/core/src/session/launch.rs` (L459-495): the folders a Session passes to the Kit; a Ghost gets no Kit plugin.
- `crates/app/src/settings_view/sections/claude.rs` (L170-273), `crates/app/src/settings_view/registry.rs` (L50-100), `crates/app/src/settings_view/sections/accounts.rs` (L110-150) (`watch_sessions`, `first_account`).
- `crates/app/src/terminal_area.rs`: grep `fn session_in` and `fn active_terminal`.
- Pattern: `crates/core/tests/sessions.rs` (L250-290) (preparing a Session and reading `--plugin-dir`).

## Files
- Modify: `crates/core/src/kit.rs`, `crates/app/src/settings_view/sections/claude.rs`, `crates/app/src/settings_view/sections/accounts.rs` (`first_account` becomes `pub(in crate::settings_view)`), `docs/UI.md` (Settings page).
- Test: `crates/core/src/kit.rs`, `crates/core/tests/sessions.rs`, `crates/app/src/e2e/settings.rs`.

## Interfaces
Consumes: a Ghost started with setting sources `user,project,local` (SP-33); the Claude section as SP-19 leaves it.

Produces, in `kit.rs`:
```rust
pub enum Whose { Yours, Project, Kiln }
pub struct AgentUse { pub name: &'static str, pub whose: Whose, pub path: Option<PathBuf> }
pub fn agents_in_use(of: &KitFor<'_>) -> Vec<AgentUse>; // finder, runner, builder, reviewer
```
`agent_names` returns `(name, path)`; `write` and `agents_in_use` share it. A project agent wins over the user's. For `Kiln` the path is the Workspace's `.kiln/kit/agents/<name>.md` when it is there and passes `check_agent`, else `None`.

## Tests
- `each_agent_says_whose_is_used` (R-G7), `kit.rs`: the Claude folder has an agent named `builder`, the project's `.claude/agents` one named `reviewer`; the four results are `Kiln`/`None`, `Kiln`/`None`, `Yours`/that file, `Project`/that file.
- `the_projects_agent_wins_over_yours` (R-G7), `kit.rs`: both folders have `builder`; `Project` with the project's path.
- `a_workspace_copy_is_kilns_with_its_path` (R-G7), `kit.rs`: a valid `.kiln/kit/agents/finder.md`; `Kiln` with that path.
- `an_own_builder_is_used_by_a_session_and_a_ghost` (R-G7), `sessions.rs`: cwd has `.claude/agents/builder.md`. A Session's `--plugin-dir` folder has no `agents/builder.md`. The same start with `ghost: true` has no `--plugin-dir` argument, so the own `builder` is the only one.
- `settings_says_whose_agent_is_used` (R-G7), e2e: the Workspace folder has `.claude/agents/builder.md`; open Settings, Claude; the row's lines (read through a `#[cfg(test)]` accessor) include `builder: this project's` and `runner: Kiln's`.

## Steps
- [ ] Write tests 1 to 3, then add `agents_in_use`. Check: they pass, and the existing Kit tests still pass.
- [ ] Add test 4; it needs no production change once SP-33 is in.
- [ ] Add one read-only row to the Claude section: key `agents`, name "Agents", description "Whose finder, runner, builder and reviewer a Session and a Ghost use. Your own of the same name wins.", `Part::Terminal`, its `store` doing nothing, no reset.
- [ ] Work out the folders when the page is opened, not on each render: the focused Session's `cwd` and account folder, else the Workspace root and the first account.
- [ ] Draw "In <folder>", then one line per agent: `<name>: yours | this project's | Kiln's`, followed by the path in muted text that wraps, or "built in". Each line is one text, so a screen reader reads it whole.
- [ ] Test 5 passes; update docs/UI.md.
- [ ] Last: the sub-plan's tests and the PLAN.md gates that cover them pass.

## Gate
Standard.

## Report
Standard.

## Out of scope
- Giving Ghosts the Kit plugin, or changing which models the Kit's agents get.
- Ghost setting sources (SP-33); removing `summary_command` (SP-19).

## Stop and report when
Standard.
