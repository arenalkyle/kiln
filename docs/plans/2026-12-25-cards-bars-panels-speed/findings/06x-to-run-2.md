# Minors that need a run or a trace, part 2

Paths are under `crates/`. Row numbers are shared by all 06 files.

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 31 | 58.2 squash-merge commit listing | not checkable (code not located) | - | - | - | - |
| 33 | 58.2 trial: B pushed before A | not checkable | - | - | - | - |
| 35 | 58.2 Save-as-Script cards | not checkable | - | - | - | - |
| 36 | 58.2 empty ghosts.json token counts | not checkable | core/src/ghost/stage.rs:136-143, :399-421 | - | - | - |
| 39 | 52.2 focused account with no figures shows an empty area | not checkable (not traced to the render) | app/src/ticker.rs:353-381 | - | - | - |
| 62 | 63.2 message for a same-option race | not checkable | app/src/phone/api.rs:253-262 | - | - | - |
| 66 | 59.1 blocked Tickets with no run get no row and escape stop-all | not checkable (held Tickets do get rows at ghosts.rs:307-331; no stop-all code found by name) | app/src/terminal_area/ghosts.rs:307-331 | - | - | - |
| 74 | Panel Start on a not-allowed Ticket can split a stop-all | not checkable (panel needs a failed or stopped run; agent-ready is not rechecked there) | app/src/ghosts_model.rs:339-341, app/src/ghosts_panel.rs:120-130 | - | - | - |
