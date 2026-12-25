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

### Check first (63.1)
- HTTP: `tiny_http` has no read time limit and no connection limit, so it cannot keep the limits above; Kiln parses with `httparse` (hyperium, already in the tree) over its own `std` listener.
- QR: `qrcodegen`, complete, no dependencies.
- `tailscale serve` as a Windows user who is not an administrator: **not checked**, the dev PC's Tailscale was not to be touched. A failure shows Tailscale's message and the command to copy; see `MANUAL-CHECKS.md`.
- An existing `serve` setting: read from `tailscale serve status --json` (`TCP`, `Web`, `AllowFunnel`, `Foreground`), from Tailscale's documented format, not from a real tailnet.

### Decisions (63.1)
- Kiln takes HTTPS port 443, else 8443, else 10000; a port with any other entry or with Funnel on is left alone, and if Tailscale's answer cannot be read nothing is run.
- The server's port is a free one picked when first switched on. Switching off runs `serve --https=N off` when Kiln's proxy is all there is on that port; otherwise Settings shows the command.
- Pairing needs no token by nature: `GET /pair`, `GET /pair.js`, `POST /pair` are the only such routes. The code travels in the URL's fragment, not in a request line, and can be typed (8 characters), as an installed web app may not share the browser's cookies.
- Without a known address (Tailscale off, or not serving Kiln) every request is refused. Tailscale is asked again every minute and on **Check again**.
- "The Tailscale name is shown, not trusted": the `Tailscale-User-Login` header is listed beside the phone and allows nothing.
- While Funnel is on for any serve port that leads to Kiln's (proxy or TCP forward, a terminal's `serve` included), every request is refused, a live code ends and no pairing is offered. A request with `Tailscale-Funnel-Request` is refused in any case (the header's name is that of Tailscale's `ipn/ipnlocal/serve.go`).
- Requests are also refused while `tailscale serve` does not lead to Kiln.
- A `phones.json` that cannot be read is never overwritten; a single bad entry is kept as it was.
- A taken port is tried again with **Try again**; paired phones can be unpaired with Phone off.
- Paired phones are in `<local app data>/phones.json`.
- Under the Phone switch, **Run it**, pairing and **Unpair** act at once; the switch itself takes effect on Save.

Left over (all minor, `crates/app/src/phone/`):

- `pair.rs` `save()` needs `sync_all` before persist.
- Switching off then on quickly races the old watcher's `serve off`.
- A live code is ended only for Funnel, and `found()` can land between the check and `begin`.
- A successful unpair clears the leftover-serve warning, which is also lost on restart.
- With the saved port taken by another program, switching off can remove that program's sole `serve` entry.
- A test checks `status.note` too early.

## 63.2 What the phone can do (builder)
- Files: new `crates/app/src/phone/api.rs`, `phone/events.rs`, `crates/app/src/terminal_area/cards.rs`, `docs/FORMATS.md`.
- Reading: Ghosts with stage and tokens, cards with their evidence as text and pictures, waiting Sessions with what they ask, todos, limits per account. Changes come as server-sent events. An open event stream checks its token, and Funnel, again before each event, and ends when either fails.
- Doing: answer, note, put aside or decline a card; answer a permission or a question of a Session; allow, stop or start a Ghost; add and tick a todo; Merge and Discard. The same functions the app calls, through the write queue, with the same safety rules for deliveries.
- **Not there, on purpose:** a terminal, a free prompt to any Session, files, settings, saving a Skill or hook. Those need the PC.
- Merge, Discard and allowing a refused command need a second request with a value from the first, within 30 s.
- A card answered on both sides: the first counts, the other is told who answered what.
- What was done from a phone is in the event log and on the card: "Answered from Pixel".
- Tests: every action against its app counterpart; the second step; both sides at once; nothing of the last list is reachable.

### Decisions (63.2)
- The event log of what a phone did is `<local app data>/phone.jsonl`: the Session event files are read as Sessions, so it is kept apart.
- A phone's picture requests name a card and a slot; the file is sent only if it begins as a PNG, JPEG, GIF or WebP.
- A phone offers only Merge and Discard on a pull request card (Chat opens a terminal) and no save option on a proposed Skill, hook or Script.
- 2026-12-24, asked by the user: the phone is to answer a Session's permission prompt or question. **Blocked**, not built: hook events do not show that a prompt is still the one on screen (a permission answered on the computer is reported only when its tool ends) or what its choices are, so typed keys could land on something else; a hook that waits for the answer would break "`kiln-hook` never blocks". The user chooses.
- 2026-12-24, decided by the user: `kiln-hook` never blocks, so a Session's permission prompts and questions stay read-only on the phone (not built).
- A phone is told a card's file from the root of its repository, else by its name alone; folders Kiln wrote into the card's own text are shortened the same way. Text an agent wrote (a refused command, a finding) is sent as written.
- Not done: answering a Session's own permission or question (see above); allowing a Ghost's Ticket. Starting a Ghost is there since 59.1's director is in the app, with no second request, as in the panel.
