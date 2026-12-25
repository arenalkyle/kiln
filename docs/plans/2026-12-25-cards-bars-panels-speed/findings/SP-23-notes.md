# SP-23 notes

- `top_bar.rs` has `TopItem`, `TOP_ITEMS`, `name_of`, `label_of`, `ordered`, `moved`, `shown`, the drag and `AppView::top_actions`; button code is no longer in `app.rs`.
- Write settings through `AppView::change_settings(f, window, cx)`: it reloads the file, applies `f`, saves, and shows a notice on failure.
- Hidden names are `settings.top_bar.hidden`; Settings is never hidden. `shown` does not read the Ghosts switch.
- The Ghosts dot is `ToolbarButton::mark` plus `motion::working_dot`, stepped: about 6 window redraws a second (60 unstepped). A child view would not help, gpui redraws its ancestors.
- Save an order with `saved_order`, which keeps names Kiln does not know.
- Another button makes room only when the pointer moves towards it (buttons differ in width).
- Linux baselines with the title bar were re-recorded; `e2e/macos` and `docs/screenshots` still show the old bar.
- Not live-checked: drag feel and the pulse.
