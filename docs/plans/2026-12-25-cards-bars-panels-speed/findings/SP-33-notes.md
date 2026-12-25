# SP-33 notes

- `Run.hook_change` (`ghost/stage.rs`) is set in `Director::ended` after every step: changed files joined by ", ", `None` when none. It is cumulative against the branch's start and stays as it was when the check says `Unsafe` or errs.
- `ghost::claude_files_changed` returns `ClaudeFiles::{AsCommitted, Changed { hooks }, Unsafe}`; `Changed` may have no hooks.
- `step_args` takes the setting sources as its last argument. Build and Fix tools now include `Agent`; Review does not.
- With `Changed`, `--setting-sources user` also leaves the repository's `CLAUDE.md` unloaded.
- `.claude/agents` is compared and denied like `skills` and `commands`; `hooks/hooks.json` and `.claude-plugin/plugin.json` under a skill are named whenever changed.
- A stacked worktree records `start` (`worktrees.json`), where its unmerged chain left what is merged, and is compared against it; `restack` moves it, for the runs above too. A new base that is itself an unmerged Kiln branch keeps that chain's `start` and the run stays stacked (`below`).
- For the owner: the user source also brings the user's `permissions.allow` and `additionalDirectories` to Ghosts.
- For the owner: after a `.claude` change later steps run without the repository's `CLAUDE.md`.
