# Minors, batch B: ghost-app

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: app/src/terminal_area/ghosts.rs. Clash: ghosts_panel.rs (71 display); run after or with A.

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 68 | 59.1 quit blocks the UI up to 15 s | open | app/src/terminal_area/ghosts.rs:42, :98-106 | small | M | terminal_area/ghosts.rs |
| 69 | 59.1 repaint every 10 s and ghosts.log read every second when idle | open (read; TICK 1 s; repaint only on a changed snapshot, so the cost is the reads) | app/src/terminal_area/ghosts.rs:37-38, :146-228 | small | M | terminal_area/ghosts.rs |
| 70 | 59.1 after a crash a run stays "working" forever with Ghosts off | open (read; Lost is only raised by a director, made only with Ghosts on) | app/src/terminal_area/ghosts.rs:157-162, core/src/ghost/director.rs:143-146 | serious | M | terminal_area/ghosts.rs, director.rs |
| 71 | 59.1 errors shown for one tick only | open | app/src/terminal_area/ghosts.rs:199, app/src/ghosts_panel.rs:359 | small | S | terminal_area/ghosts.rs |
