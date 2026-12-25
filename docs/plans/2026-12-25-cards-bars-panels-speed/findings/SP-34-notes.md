# SP-34 notes
- `ticket::allowed_by(dirs, ws, index, ticket, repos)` (pub(crate)) names the Ticket whose yes counts; `GhostState.by` and `kiln show --json` `allowed_by` give it outside `core`.
- Also public, not in PLAN.md: `ticket::is_below_a_yes(dirs, ws, ticket)`, used by `kiln update --parent`.
- A grant's `covers` (ID -> created) is filled by `allow_agent_ready`, a card's yes and `cover_moved`; it is left out of `Grant` equality.
- For SP-40: `request_agent_ready` still raises one card per Ticket, and its text does not say that a yes covers the tree.
- A covered Ticket's sidebar switch shows on; switching it off changes nothing (open question).
