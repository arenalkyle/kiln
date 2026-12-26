# Minors, batch C: phone-server

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: app/src/phone/{api,redact,server,mod,push,pair}.rs. Clash: app.rs not expected; 63 also needs web/app.js (coordinate with D).

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 10 | 64.2 paired() ignores Tailscale/Funnel | open | app/src/phone/mod.rs:428-431 | small | S | phone/mod.rs |
| 12 | 64.2 push sends one after another | open | app/src/phone/push.rs:549-567 | small | S | push.rs |
| 13 | 64.2 push failures other than 404/410 are silent | open | app/src/phone/push.rs:555 | small | S | push.rs |
| 14 | 64.2 push.json (VAPID key) not synced before persist | open | app/src/phone/push.rs:322-326 | small | S | push.rs |
| 15 | 64.2 push.json read on the UI thread | open | app/src/phone/mod.rs:436-445, app/src/phone/pair.rs:320-322 | small | S | phone/mod.rs, pair.rs, push.rs |
| 54 | 63.2 free-text and unknown absolute paths reach the phone | open | app/src/phone/redact.rs:49-95, api.rs:438-460 | serious | M | redact.rs, api.rs |
| 55 | 63.2 option, session, waiting and title text not scrubbed | open (todo text not seen) | app/src/phone/api.rs:~476, ~580, ~605 | serious | S | api.rs, redact.rs |
| 57 | 63.2 no phone.jsonl line on a 202 | open | app/src/phone/api.rs:144-146, :393-397 | small | S | api.rs |
| 58 | 63.2 a UNC picture path is read | open | app/src/phone/api.rs:636 | serious | S | api.rs |
| 59 | 63.2 one phone can take all 4 streams | open | app/src/phone/server.rs:274-280 | small | S | server.rs |
| 60 | 63.2 Funnel noticed up to a minute late | open (funnel requests are refused at server.rs:228-232) | app/src/phone/mod.rs:29, :139 | small | S | phone/mod.rs |
| 61 | 63.2 Ghosts not filtered by Workspace on the phone | open | app/src/phone/api.rs:~572 | serious | S | api.rs |
| 63 | 63.2 allow a Ghost's Ticket from the phone | open (only start and stop) | app/src/phone/api.rs:694-705, :379-384 | small | M | api.rs, web/app.js |
| 73 | Phone start still running after 90 s is not logged | open (same code as 57) | app/src/phone/api.rs:393-399 | small | S | api.rs |
