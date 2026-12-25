# Phase 57: Ghosts, one run

[ADR-0020](../adr/0020-ticket-repository.md), [ADR-0021](../adr/0021-ghost-sessions.md). A Ghost is an agent Session without a terminal that works on one Ticket and ends in a pull request.

## 57.1 Repository, label and worktree (builder)
- Files: `crates/core/src/ticket/mod.rs`, `ticket/file.rs`, `crates/core/src/index/mod.rs`, new `crates/core/src/git/worktree.rs`, `crates/cli/src/tickets.rs`, `crates/app/src/sidebar.rs`, `tickets_model.rs`, `docs/FORMATS.md`, `docs/CLI.md`.
- **`repo`**, a new optional key of a Ticket: the repository's name as in Settings, or a path. Without one, the nearest parent's that has it. `kiln show` says where it came from. The Ticket detail has a picker with the pinned and recent folders.
- A path is only right on one PC, so the Ticket holds a name and `[[repos]]` in Settings maps it to a folder.
- **`agent-ready`** is an ordinary label with a switch in the Ticket detail. It counts when the user set it: in the app, or with `kiln` where `KILN_SESSION` is not set. With it set, `kiln update --label agent-ready` raises a card "Let a Ghost work on TIX-4?" instead. The user's yes is kept in local app data beside the Ticket's ID, so a label written straight into the file starts nothing without a card.
- **Worktrees:** `add(repo, branch, base)`, `remove(path)`, `list()`. They are in `<local app data>/worktrees/<repo>/<ticket>`, on branch `ghost/<ticket>-<short title>`. Removing refuses with uncommitted or unpushed work. Only worktrees Kiln made, by its own list, are ever removed.
- Tests: inheriting `repo` over several parents; an unknown name; round trip of the file; label from a Session, the app and the file; worktrees with spaces, a branch that exists, a deleted folder, a repository with no commits.

Decisions (57.1):
- The approval is kept in `ticket_prefs.json` with the Ticket's `created` timestamp, repository and folder, and forgotten when the label is seen gone.
- A change of repository or folder ends the approval; a change of the body does not.
- A card's `yes` is refused where `KILN_SESSION` is set; its options are `yes` and `no`. The label is compared ignoring case.
- No `kiln` flag sets `repo`; a parent's `repo` is read from the parent files, so the index schema does not change.
- Unpushed means on no remote and not part of the base. Ignored files do not block removing a worktree. The branch is never deleted.

Left for 57.2:
- (a) core `git/worktree.rs`: a `git worktree add` killed at the time limit leaves a partial folder that stays listed and is returned as good. Mark it unfinished and have `add` refuse it.
- (b) app `sidebar.rs` `refresh_ghost`: also call it after a Settings folder change and after a card yes.

## 57.2 The run (builder)
- Files: new `crates/core/src/ghost/mod.rs` and `ghost/run.rs`, `crates/core/src/session/mod.rs`, new `crates/core/kit/skills/ghost/SKILL.md`, `GLOSSARY.md`, `docs/FORMATS.md`.
- One step of a Ghost is one `claude -p` process in its worktree: `--output-format stream-json`, `--session-id`, `--settings` (Kiln's hooks), `--permission-mode auto`, the job's `--model`, only the tools the job needs, `--strict-mcp-config` with the servers the repository's settings name, the account of the folder.
- It is a Session: event log, snapshots, usage and Session card work as for any other. Its record says `ghost` and has no number and no terminal. No Primer; the `ghost` skill and a short task text are all it gets: the Ticket, its parent's goal, the repository's rules by path, what is expected.
- **Near-zero output.** The skill allows: code and commits, `kiln stage`, `kiln decide`, `kiln propose`, and at the end one JSON object: done or not, pull request title, body of at most 120 words, open problems. No other text. What the app shows comes from hook events.
- **Blocked:** it raises a card, marked urgent, and ends. The answer resumes the conversation (`--resume`) with the answer as its prompt. The same for a permission the auto mode refused, which the user may allow for this run.
- Stop: a gentle end, then a kill of the process and its children after 10 s. The worktree stays.
- Limits: 60 minutes per step, 3 rounds of fixing, then a card.
- Check first, with a real Claude and one small Ticket: that hooks and skills load in `-p`; what auto mode does there when it refuses, and how to tell; that `--resume` works in the same worktree; the size of the first request, which should be under 15,000 tokens. If auto mode falls back to asking, the run ends with a card saying auto mode is not available, and never runs with permissions skipped.
- Tests: a fake `claude` that plays recorded streams: done, blocked, refused, killed, garbage output, no final object.
- Done when: a real Ghost fixes a one-line Ticket in a test repository and leaves one commit, with under 2,000 output tokens apart from code.

Checked (57.2, Claude Code 2.1.358, sonnet, 5 runs in a throwaway repository, 1,447 output tokens in all). `claude` was started by hand with the step's flags, not through `run_step`:
- Hooks and the plugin's skill load in `-p`; the init line says `permissionMode` `auto`. The one-line Ticket left one commit and the JSON object, 305 output tokens.
- A refusal is a `system` line with `subtype` `permission_denied` (`decision_reason_type` `classifier`), and the final `result` line lists it in `permission_denials`. The run goes on; it does not ask.
- `--resume` continues the conversation in the same worktree.
- First request: 22,461 tokens with the user's settings source, 14,449 with `--setting-sources project,local` (measured without the skill text, which adds about 400).
- Not checked live: that `--allowedTools` lifts a refusal on resume, auto mode on haiku, and `--append-system-prompt-file` with the task as the prompt (added after the runs).

Decisions (57.2):
- Changed by [ADR-0028](../adr/0028-ghosts-like-sessions.md): a step loads `--setting-sources user,project,local` (the first request is about 22,500 tokens). The step's settings hold only Kiln's hooks, `claudeMdExcludes` (not the account's own memory files) and Kiln's `deny` rules, and are removed after the step. Build and fix steps may use `Agent`.
- A user `settings.json` that exists and cannot be read or parsed fails the step with a card; a BOM is skipped.
- MCP servers come from the account's `projects[<repo>]`, then `.mcp.json` of the worktree's base commit, then the account's own; never from a file a Ghost can write.
- What a step leaves running is killed when it ends (process group; job object on Windows).
- Each step is its own Session; the conversation id is Claude's. "Its record says ghost" is the `session_ghost` log line.
- Of the agent command only the program counts, so a Ghost never gets the user's extra flags.
- The skill's text is appended to the system prompt of every step (`--append-system-prompt-file`); the prompt on stdin is the task. A skill argument is not used: whether `` !`command` `` in it runs is not ruled out by Claude Code's documentation.
- `--permission-prompts none`: what auto mode would ask about is refused.
- A refused command is allowed only as its exact rule, for one step; a command with `*`, double quotes, line breaks or unpaired parentheses gets no rule. A file rule names an absolute path as `//...` (`//c/...` on Windows); a relative path or one with pattern characters gets none.
- Every end but done and stopped leaves an urgent card.
- A `git worktree add` that ends by itself with the folder there (a failing hook) is complete; only one killed or timed out stays unfinished.
- Windows has no gentle end for a console process: `taskkill /T`, then a forced kill after 10 s.
- Changed by [ADR-0028](../adr/0028-ghosts-like-sessions.md): before every step `.claude/settings.json`, `settings.local.json`, `skills`, `commands` and `agents`, nested ones too, are compared with the base commit's (for a stacked branch, with the commit where its unmerged chain started). If they differ, the step runs with `--setting-sources user`. A link, a file that cannot be read, or `.claude` files in a folder Kiln has no record of end in a card. Committed hooks run. After each step the run records the changed hook and settings files, and the `hooks.json` and plugin manifests under `skills` (`hook_change`). `Edit` deny rules cover all five.
- An MCP server with a relative command or script argument, or a path into the worktree, is refused with a card. Claude's own environment gets `NoDefaultCurrentDirectoryInExePath=1`, a Python server `PYTHONSAFEPATH=1`.
- Every `@` that could mention a file gets a space after it, in the task and in card answers.

Limits (57.2), not closed:
- What committed project settings, hooks or skills run from the worktree (a hook script, say) is the Ghost's to change. A hook runs outside auto mode's checks, so a Ghost could edit a script a hook runs (a known limit, accepted in [ADR-0028](../adr/0028-ghosts-like-sessions.md)). A Ghost's `Bash` can also write `.claude` during a step; the next step does not load it, the running one may.
- `npx` and `bunx` prefer a package of the worktree's `node_modules`; `uv run`, `npm run` and the like read their project there; Python before 3.11 ignores `PYTHONSAFEPATH`. Give such a server an absolute command outside the repository. Secrets written in an MCP server's definition are in the step's `0600` file.
- Unix: a process that left the group is found while its parents live, by a listing every 500 ms; one orphaned between two listings stays. Windows uses a job that ends with Kiln; Unix has nothing like it when Kiln dies.
- Step files of a Kiln that died are removed at the next step, not at Kiln's start.
