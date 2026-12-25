# SP-33 notes

- `Run.hook_change` (`ghost/stage.rs`) is set in `Director::ended` after every step: changed files joined by ", ", `None` when none. It is cumulative against the branch's start and stays as it was when the check says `Unsafe` or errs.
- `ghost::claude_files_changed` returns `ClaudeFiles::{AsCommitted, Changed { hooks }, Unsafe}`; `Changed` may have no hooks.
- `step_args` takes the setting sources as its last argument. Build and Fix tools now include `Agent`; Review does not.
- With `Changed`, `--setting-sources user` also leaves the repository's `CLAUDE.md` unloaded.
- `.claude/agents` is neither compared nor denied, although agent frontmatter can carry hooks: open.
