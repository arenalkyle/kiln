# SP-40 notes

- `ghost::tree_card::update` runs after every tick and shutdown; the card carries `meta.ghost_root`, `counted` and `result.tree`. `cards::counts` says whether it counts.
- `hook_change` holds only file names, so the part's note does not say that they changed (R-G2).
- Tree cards are made whether or not result cards are switched on.
- `hold` ignores a draft's `parts` and `ticket`, and leaves the pictures of a replaced hand-in on disk.
- Ghost runs that had finished before the upgrade get a card at the first tick.
