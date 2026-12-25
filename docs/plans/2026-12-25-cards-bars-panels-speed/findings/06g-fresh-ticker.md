# Minors, batch G: fresh-ticker

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: core/src/fresh.rs, core/src/session/mod.rs, live_card.rs, ticker.rs, e2e/fresh.rs. Clash: ticker.rs (49, 51).

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 48 | 55.2 the 6,000 cap can drop "Open cards" | open | core/src/fresh.rs:405-412 | small | S | fresh.rs |
| 49 | 55.2 fresh button pops in without the wipe | open | app/src/live_card.rs:40-81, app/src/ticker.rs:1200-1205 | small | S | live_card.rs, ticker.rs |
| 50 | 55.2 Scratch continuation binds a quoted Ticket ID | open (read; the first prompt is scanned) | core/src/session/mod.rs:370-375 | small | S | session/mod.rs, fresh.rs |
| 51 | 55.2 suggestion hides lower status items in narrow windows | open (a design choice) | app/src/ticker.rs:1187-1203 | small | S | ticker.rs |
| 52 | 55.2 `[1m]` per-model key never matches | open (read; exact match, stored model string not traced) | core/src/fresh.rs:60-63 | small | S | fresh.rs |
| 53 | 55.2 e2e does not assert unsubmitted, account, model | open | app/src/e2e/fresh.rs:44 | small | S | e2e/fresh.rs |
