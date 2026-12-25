# Phase 64: Phone, the app

## 64.1 The page (builder)
- Files: new `crates/app/src/phone/web/` (HTML, CSS, JavaScript, manifest, icons), `phone/server.rs` (its routes), `docs/screenshots/`, `MANUAL-CHECKS.md`.
- A web app for the home screen, built into Kiln's binary. Plain JavaScript, no framework, no build step, nothing loaded from elsewhere; a strict content policy.
- Four views with a bar at the bottom: **Needs you** (cards, permissions, questions, urgent first), **Ghosts**, **Todo**, **Usage**. One view is on screen, the first by default.
- A card has the layout of 53.2 for one hand: buttons at the bottom, at least 44 px, the text box above the keyboard, the phone's own dictation works. Merge asks once more in the same place.
- Agent text is set as text, never as HTML.
- Not connected: the last state, greyed, with its time. Nothing is sent later by itself.
- Kiln's colours and icons, light and dark; reduced motion; screen readers.
- Tests: the page against a fake server in a browser, skipped with a message when there is none: pairing, each view, agent text with markup, connection lost. Screenshots at 390 px.
- By hand: an iPhone and an Android phone, installed on the home screen.

### Decisions (64.1)
- Session permission prompts and questions are shown, not answered, on the phone (user). No "always allow".
- Order in Needs you: urgent cards, Sessions that wait, then the rest (decisions first, oldest first); put-aside cards are folded below.
- A Ghost has Stop or Start on its own row, as the panel does; a Ghost is not started by Ticket ID.
- Nothing is stored on the phone: after the app is closed there is no last state until Kiln answers.
- With all four event streams taken (`503`) the state is asked for every 5 s and a stream is tried again every 30 s.
- `GET /` without a token is the pairing page, as an app on the home screen may not share the browser's cookie.
- The system font; Kiln's colours, icon and view icons.

## 64.2 Notifications and staying awake (builder)
Built. Not tried on a real phone (MANUAL-CHECKS 64.2).

- Files: new `crates/app/src/phone/push.rs`, `crates/app/src/phone/web/`, `crates/app/src/notifications.rs`, `crates/app/src/awake.rs`, `settings_view/sections/phone.rs`, `docs/USER_GUIDE.md`.
- Web Push with keys Kiln makes on this PC. One notification for each new decision, permission, question, failed Ghost and pull request ready to merge. A press opens that card.
- The text names the kind, the Ticket's ID and nothing else: "TIX-4 has a decision for you".
- They follow the mute button, a switch per kind, and none is sent while the user is on Kiln at the PC. An answered card takes its notification back where the phone allows it.
- **Awake:** the PC stays awake while any agent works, Ghosts included, as today; and with a paired phone also while something waits for an answer (`keep_awake`), for at most 12 hours without a sign of the user. The screen may go off.
- Check first: a crate for Web Push encryption that is maintained and has no heavy tree; delivery to an iPhone's home screen app. Fallback without a good crate: an [ntfy](https://ntfy.sh) address the user enters, with the same short text.
- Tests: the encrypted message against the published test vectors; an address that is gone unpairs its notifications; who gets what and when; the 12 hours.
- By hand: both phones, locked; the PC still reachable after an hour with a card open.
- Done when: a Ghost's question reaches the locked phone within 10 s, and its answer there lets the Ghost go on.

### Decisions (64.2)
- Crate check (2026-12-24): `p256` 0.14, `aes-gcm` 0.11, `hkdf` 0.13 (RustCrypto, MIT or Apache-2.0, MSRV 1.85), `ureq` 3.6 (MIT or Apache-2.0, MSRV 1.85), `base64` (already in the tree). `rustls` with `ring`, not the default `aws-lc-rs`, which needs a C build; about 30 small crates added. `webpki-roots` is CDLA-Permissive-2.0. Good enough, so no ntfy fallback.
- `ureq` is held at `~3.6`: the resolver that refuses local addresses is in its unversioned API.
- Delivery to an iPhone's home screen app is not checked: it needs a real phone (MANUAL-CHECKS 64.2).
- "On Kiln at the PC" is a Kiln window with the keyboard and a key or mouse event within 2 minutes. What is held back is not sent later.
- Notifications are taken back by the phone when the next one arrives or the app is opened; a message that only takes back would have to show a notification itself.
- A pull request counts when its card says it can be merged. A Scratch Session is named "Kiln".
- The signature's contact is `mailto:kiln@example.com`, as nothing personal is in the source.
- A sign of the user is a key or mouse event in a Kiln window, a window getting or losing the keyboard, or an action from a phone; Kiln's start counts as one. A window that only keeps the keyboard is not one.
- Waiting is an open decision card that is not put aside, or a Session that waits, while Phone is on, a phone is paired and the last poll is fresh. `[phone] keep_awake` governs it, apart from the general setting.
