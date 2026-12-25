# Minors not in a batch: fixed, gone or left over

Paths are under `crates/`. Row numbers are shared by all 06 files.

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 9 | 64.2 awake.seen only updated on focus | fixed | app/src/notifications.rs:100-106, app/src/phone/api.rs:133 | - | - | - |
| 11 | 64.2 tests for put-aside, unpair, keep_awake off | fixed | app/src/e2e/phone.rs:200-212,375; e2e/settings_new.rs:90; app/src/awake.rs:146-149 | - | - | - |
| 23 | Two Ghost hook cards | gone (Ghosts run with committed hooks) | - | - | - | - |
| 25 | Added account: Claude resume runs under own login | fixed | app/src/terminal_area/restoring.rs:430-432 | - | - | - |
| 26 | 62.2 WSL, git-bash, UNC home paths save the user name | fixed (read; generic root and share rules catch them, no test for these forms) | core/src/retro/score.rs:267-330, :354-368 | - | - | score_tests.rs if a test is wanted |
| 27 | 58.2 one_pr chain deadlock | fixed, commit 56ed49f | core/src/ghost/queue.rs:60-67 | - | - | - |
| 28 | 58.2 empty lease | fixed | core/src/ghost/pr.rs:258-275 | - | - | - |
| 37 | Catch-up summary loads the global CLAUDE.md | gone (Catch up is removed) | - | - | - | - |
| 64 | 63.2 start answers 200 before the director acts | fixed (read) | app/src/phone/api.rs:386-399 | - | - | - |
| 72 | 59.1 Open button due in 59.2 | fixed | app/src/ghosts_panel.rs:134-141 | - | - | - |
| 76 | 60.1 tree redraws every 3 s when idle | fixed | app/src/graph_tree.rs:325-329 | - | - | - |
| 84 | 64.1 "Last state from" shows the watchdog time | fixed (read; set only on received data) | app/src/phone/web/app.js:~545-550 | - | - | - |
