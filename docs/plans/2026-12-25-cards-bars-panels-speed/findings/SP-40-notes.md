# SP-40 notes

- `ghost::tree_card::Watch` runs after every tick and shutdown, and rebuilds only when the runs, the cards file, a Ticket file, the Ticket prefs or the repositories changed. A change to a Session's log alone waits for the next such change. A rebuild opens and syncs the index once more (the tick keeps none).
- A rerun after "Got it" shows only its own content. Not fixed: a rerun while the old card is still open merges the old content into it, so one that hands nothing in still shows it; a fix step must keep it, and nothing on a run tells the two apart.
- `hold` ignores a draft's `parts` and `ticket`, and leaves the pictures of a replaced hand-in on disk.

## For the owner

- After the upgrade every Ghost run that had already finished gets a card at the first tick.
- Tree cards ignore the result cards switch.
- Attaching one Ghost Session resolves the whole tree card.
