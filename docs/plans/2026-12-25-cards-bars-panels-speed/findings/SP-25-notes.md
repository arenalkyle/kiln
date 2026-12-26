# SP-25 notes (for SP-26, SP-28)

- Sizes in the strip come from `Ticker::size` (drag preview, else `status_bar_text`); use `button_height`, `icon_side`, `bar_content` for new buttons. The strip sets the text size; segments set none.
- A `Button`'s own label and icon take the button's size: put sized ones in `bar_content` as a child, with `accessibility_label`, and `px_0` when icon only.
- The 4 px `status-resize` handle covers the strip's top edge and occludes it (right-click there does not reach the strip).
- `painted("strip")` is the whole strip, top border included.
- A Settings test must call `open_section_of(key)` before `focus_row(key)`: one section is on screen. A disabled button takes no focus.
