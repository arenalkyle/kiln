# Minors, batch A: ghost-core

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: core/src/ghost/*, cli/src/ghost.rs, ghosts_model.rs (34). Clash: 65 also touches terminal_area/ghosts.rs; do 65 alone or last.

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 29 | 58.2 coming() waits for a child in the queue that never starts | open | core/src/ghost/pr.rs:159-196, queue.rs:134-156 | serious | M | ghost/pr.rs, queue.rs |
| 32 | 58.2 Ghost stop on a sibling holds the PR, no card | open | core/src/ghost/pr.rs:144-146, director.rs:139-142 | serious | S | ghost/pr.rs, director.rs |
| 34 | 58.2 follower shows no PR URL while the PR is open | open (read) | core/src/ghost/pr.rs:229-252, app/src/ghosts_model.rs:321 | small | S | ghost/pr.rs, ghosts_model.rs |
| 65 | 59.1 runs keyed by Ticket ID only (two Workspaces collide) | open | core/src/ghost/stage.rs State.runs | serious | L | ghost/stage.rs, director.rs, terminal_area/ghosts.rs, cli/src/ghost.rs |
| 67 | 59.1 `kiln ghost start` refuses while the app holds the lock | open | cli/src/ghost.rs:155, core/src/ghost/director.rs:624-625 | small | M | cli/src/ghost.rs, director.rs |
