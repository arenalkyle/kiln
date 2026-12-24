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
