# SP-39 notes

## Built

- Result cards are on by default. The row is `result_cards`, "Cards for finished Sessions"; `scratch_result_cards` is gone and an old settings file keeps it as an unknown key. A stored per-Ticket off still wins, and a hand-in always shows.
- `result::home` groups a hand-in by Ticket. An open card of that Ticket is replaced when this Session alone is on it, and joined when others are.
- `card_result` lines now carry `options`; a line without them leaves the card's options as they were.
- Every resolve of a result card, the app's dismiss included, holds `decide::lock` and reloads inside it. Nothing under the lock may lock again. The app answers on a background thread.
- The dismiss label is "Got it".

## For the next sub-plans

- `result::session_facts(index, dirs, s)`, `result::add_facts(total, one, first)` and `result_record::copy_pairs(ws, card, pairs)` are `pub(crate)`.
- `card.result.facts.sessions` lists every Session of a card; `facts.tickets` lists its Tickets.
- Cards raised before this have no `result` record: they count as covering their Session but are never settled or joined.
- Changed outside the listed files: `cards.rs` (options on `card_result`), the CLI card tests, the git result card test, the result cards smoke scenario and the Linux baselines of the settings previews and the Ticket timeline.

## Open

- A card whose first figures came from a shared Session never gets a cost (the literal `add_facts` rule).
- An automatic join by a newer Session with no message keeps the older headline and body.
- A merged card can hold more than 12 page and picture files.
- With cards on by default, each sync runs a git diff for a finished Scratch Session with no changes until it is 24 hours old.
- After "Got it", a Session that is still finished raises a card with its whole figures again.
- macOS baselines for the settings previews and the Ticket timeline are not re-recorded.
