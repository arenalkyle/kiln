# A phone can answer cards over the user's Tailscale network

_2026-12-23. Asked by the user. Not built yet (Phases 63 and 64)._

Ghosts wait for answers while the user is away from the PC. The last round advised against remote access; the user wants it, for cards, Ghosts and todos.

Kiln serves a small web app on `127.0.0.1`. The user's own Tailscale makes it reachable, with HTTPS, on their network only. The phone puts it on its home screen and is paired with a QR code.

- Off by default. Never Tailscale Funnel, never a listener on another address.
- A token for each phone; every request needs it, also from the PC itself. Unpairing ends it.
- It can do what a card can, Merge included after a second press. It has no terminal, no free prompt, no files, no settings, and cannot save Skills or hooks.
- Notifications pass Apple's or Google's servers, encrypted, and name only the kind and the Ticket's ID.
- The rule that the hook uses no network stands; this is the app.

## Considered Options

- **Claude's Remote Control**: it covers a conversation from the phone and stays the way to do that. It does not know Kiln's cards, Ghosts or todos.
- **A server of Kiln's own on the internet**: rejected; accounts, cost, and other people's data.
- **A native phone app**: rejected; two stores and two code bases for four lists.

## Consequences

- The PC has to be on. Kiln keeps it awake while a phone is paired and something waits.
- A lost phone can answer cards until it is unpaired.
