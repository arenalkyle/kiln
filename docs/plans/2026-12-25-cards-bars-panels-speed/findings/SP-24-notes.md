# SP-24 notes

- The one card button is `ticker::CARDS` ("cards"), also the only panel origin from the status bar, `perform` included. Its text comes from `ticker_model::card_button`.
- Removed: the chips, `Place::Session`, `CardsPanel::toggle`, `TickerAction::None`. Added: `CardsPanel::close_from`, test-only `CardsPanel::view`.
- `gpui-component` `Button` has no `aria_label`; the accessible name is `accessibility_label`.
- With more than one account the name shows even when no figure is left; with no figure before hiding, "no figures yet" follows it (`status_bar_model::with_account`).
- 41 Linux screenshots re-recorded (every screen with the status bar). The macOS ones of the same names, and `docs/screenshots`, are stale until CI records them.
