# Phase 63: Phone, the server

[ADR-0023](../adr/0023-phone-access.md). For looking after Ghosts, cards and todos from a phone, over the user's own Tailscale network. Off until switched on.

## 63.1 Server and pairing (builder)
- Files: new `crates/app/src/phone/mod.rs`, `phone/server.rs`, `phone/pair.rs`, `phone/tailscale.rs`, `settings_view/sections/phone.rs`, `crates/app/Cargo.toml`, `docs/FORMATS.md`, `docs/USER_GUIDE.md`.
- The server listens on `127.0.0.1` only. `tailscale serve` puts it on the user's network with HTTPS, which web apps need for notifications. Kiln shows the exact command and runs it when the user presses the button; it never uses Funnel, and says so when Funnel is on for that port.
- **Pairing:** Settings shows a QR code with the address and a code that is valid once, for 5 minutes. The phone gets a random token in a cookie (`HttpOnly`, `Secure`, `SameSite=Strict`). Kiln keeps only its hash, a name for the phone and when it was last seen. Unpairing ends it at once.
- Every request needs the token, also from this PC: other programs reach `127.0.0.1` too. `Host` and `Origin` must match the address. 10 wrong codes end pairing. The Tailscale name is shown, not trusted.
- Limits: 64 KiB per request, 8 connections, time limits, no directory of files, no path ever taken from a request.
- Check first: a small HTTP server and a QR crate that are maintained and light (reason in the commit); `tailscale serve` for a user who is not an administrator on Windows; what an existing `serve` setting of the user looks like, which is never overwritten.
- Tests: every route without a token, with an old one, a foreign `Host` or `Origin`; a code used twice or late; an oversized request; the port taken.
- A reviewer looks at this sub-phase for security alone, besides the usual review.

## 63.2 What the phone can do (builder)
- Files: new `crates/app/src/phone/api.rs`, `phone/events.rs`, `crates/app/src/terminal_area/cards.rs`, `docs/FORMATS.md`.
- Reading: Ghosts with stage and tokens, cards with their evidence as text and pictures, waiting Sessions with what they ask, todos, limits per account. Changes come as server-sent events.
- Doing: answer, note, put aside or decline a card; answer a permission or a question of a Session; allow, stop or start a Ghost; add and tick a todo; Merge and Discard. The same functions the app calls, through the write queue, with the same safety rules for deliveries.
- **Not there, on purpose:** a terminal, a free prompt to any Session, files, settings, saving a Skill or hook. Those need the PC.
- Merge, Discard and allowing a refused command need a second request with a value from the first, within 30 s.
- A card answered on both sides: the first counts, the other is told who answered what.
- What was done from a phone is in the event log and on the card: "Answered from Pixel".
- Tests: every action against its app counterpart; the second step; both sides at once; nothing of the last list is reachable.
