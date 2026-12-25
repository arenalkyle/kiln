# SP-38 notes

- `result::hand_in` puts only the card's `ticket` in `result.facts.tickets` (none for Scratch without one); part Tickets are not canonicalised or listed. SP-39 replaces this with `home`.
- A card is replaced when it is open, has `meta.handed` true and lists the Session in `result.facts.sessions`. A replace keeps the card's `options` and `session`, as `card_result` does not carry them.
- `cards show --json` and `kiln result --json` (`cli/src/cards.rs` `card_json`) do not carry `result`; tests read it from `CardStore`.
- `CheckedResult::ticket()` gives the cleaned draft `ticket`; SP-39 and SP-40 need the same for parts.
- A second hand-in numbers its pictures after the old ones, then `prune_pictures` removes the old files.
