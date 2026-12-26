# Minors, batch F: shell-accounts

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: app/src/terminal_area/launch.rs, restoring.rs. Clash: start_box.rs (account choice).

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 24 | Added account: split and new-tab shells run under own login | open (read; restored shells not traced) | app/src/terminal_area/launch.rs:463-466, :918-940 | serious | M | terminal_area/launch.rs, restoring.rs |
| 47 | 55.2 "continued" set before the paste succeeds | open | app/src/terminal_area/launch.rs:225-230, :262-266 | small | S | terminal_area/launch.rs |
