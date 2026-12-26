# SP-45 notes

- `cards_model`: `effective_choice`, `stepped`, `How`, `answer_for`, `OptionRow::tag`; `CardView.ticket` (`who` no longer names the Ticket, `copy.rs` adds it back).
- Header in `cards_panel/card.rs` is shared by every card kind; widen button only on cards with option rows.
- Copy text still says "(Recommended)" and lists every row's trade; the screen says "default" and shows the chosen row's only.
- `drop_hidden_look` also folds the wide panel once its card has neither a result nor option rows. A wide Decision card has two columns only with all three boxes.
- e2e `card_text` drags use fixed x positions over an option row: a layout change there moves them.
- Re-recorded: `card-agent`, `card-finding` (both themes), `cards-panel`, `light-theme`. macOS copies are stale.
- With "Open" and "Decline" both present, "Decline" wraps to a second button line in the Options box.
