# Minors, batch D: phone-web

Paths are under `crates/`. Row numbers are shared by all 06 files.

Files: app/src/phone/web/{app.js,app.css}. Clash: 56 depends on the result-card redesign.

| # | Item | Verdict | File:line | Sev | Size | Files a fix touches |
|---|---|---|---|---|---|---|
| 56 | 63.2 diff and mock not sent | open (only a diff bool is sent; recheck after the result-card redesign) | app/src/phone/api.rs card_json, core/src/cards.rs:175-178 | small | M | api.rs, web/app.js |
| 81 | 64.1 new urgent card is added at the bottom while focused | open | app/src/phone/web/app.js:~97-99 | small | S | web/app.js |
| 82 | 64.1 answered cards stay above urgent ones | open | app/src/phone/web/app.js:~343-355 | small | S | web/app.js |
| 83 | 64.1 a 503 retry greys the page | open (read) | app/src/phone/web/app.js ask(), events.onerror | small | S | web/app.js |
| 85 | 64.1 pictures cannot be enlarged | open | `app/src/phone/web/app.js (213-216)`, app.css:44-46 | small | S | web/app.js, app.css |
