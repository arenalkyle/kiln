# SP-34 notes
- `ticket::allowed_by(dirs, ws, index, ticket, repos)` (pub(crate)) names the Ticket whose yes counts; `GhostState.by` and `kiln show --json` `allowed_by` give it outside `core`.
- Also public, not in PLAN.md: `ticket::is_below_a_yes(dirs, ws, ticket)`, used by `kiln update --parent`.
- A grant's `covers` (ID -> created) is filled by `allow_agent_ready`, a card's yes and `cover_moved`; it is left out of `Grant` equality.
- For SP-40: `request_agent_ready` still raises one card per Ticket, and its text does not say that a yes covers the tree.
- Decision 038: switching a covered Ticket off stores `ghost_off` for it (`ticket::switch_agent_ready`, the sidebar's only call). `allowed_by` answers `None` for it and its tree; `allow_agent_ready` and a card's yes on it clear it.
- A Ticket below a switched-off one stays off also with a yes of its own; `request_agent_ready` cards for it change nothing until the upper one is switched on.
