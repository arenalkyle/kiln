# Phase 48: The Settings page

Asked: Settings needs a massive improvement. Today it is one long column with Save at the very end.

## 48.1 Sections, search and a fixed footer (builder)
- Files: `crates/app/src/settings_view.rs`, `crates/app/src/settings_view/sections/*.rs`, new `settings_view/registry.rs`, `e2e/settings.rs` (new), `docs/UI.md` ("Settings", new).
- It fills the window as now; terminals keep running behind it.
- **Left:** a list of sections, 200 px: General, Claude, Terminal, Status bar, Notifications and sound, Layout, Shortcuts, Tickets, Reviewer, Tokens, Accounts, Ghosts, Retro, Phone. A section without content yet is not listed. One section shows at a time; the choice is kept while Kiln runs. Under 820 px of window width the list becomes a row on top.
- **Top:** a search box with the keyboard on opening. It filters settings of all sections by name, description and key, grouped by section. Esc clears it, a second Esc closes the page.
- **Bottom, always on screen:** Save and Close at the right, "3 unsaved changes" at the left. Quit Kiln moves to General. Close with unsaved changes asks in the footer itself: Save, Discard, Keep editing. Ctrl+S (Cmd+S) saves. An error names its setting, opens its section and scrolls to it.
- Each section file holds a table with one row per setting: key, name, one-line description, default, what it changes (for 48.2). `registry.rs` only collects the tables, so a later section never touches it. Search, unsaved count and previews all read it. A test fails when a key of `Settings` has no row.
- Each changed setting shows a small "Reset to default".
- Tests: search by each field; unsaved count goes back to 0 when a value is put back; footer visible at the smallest window size; an error in a section that is not shown; keyboard only.
- Done when: every setting of today can be found by search, changed and saved without scrolling.
- The view shows `Settings::unusable_keys()`: each value of the file that was refused, by name (44.2 reports them through validation, and nothing displays them yet).

Decisions (48.1):
- Every key of `Settings` has a row; one the page does not show yet has no control, so it is neither listed nor searched. A later sub-phase gives it one.
- Each switch is its own row under its own name, as is each sound.
- "Reset to default" shows on a value that differs from the default, saved or not. Workspace and ID prefix have none.
- The footer says nothing when there is nothing unsaved. Close asks with Save, Keep editing and Discard; Keep editing has the keyboard.
- Unusable values are named by their key, under the search box.
- Kiln sets no smallest window size; the footer is tested at 480 x 320.

## 48.2 Previews (builder)
- Files: new `crates/app/src/settings_view/preview.rs`, `settings_view/sections/*.rs`, `e2e/settings.rs`, `docs/UI.md`.
- **Right side**, 300 px, from a window width of 1,100 px: a preview of the setting under the pointer or with the keyboard focus, else the one last changed. Narrower, it opens under the row on focus.
- A small drawn Kiln window (plain GPUI shapes from the design tokens, no picture files) with the part the setting changes highlighted and the rest quiet. It follows the unsaved value: switch Tickets on and the sidebar comes in.
- Under it: name, what it does in one or two sentences, the default, and when it takes effect if not at once.
- Sounds have a Play button there. A setting with nothing to see has the text only.
- Scenes are a small enum (`Sidebar`, `StatusBar`, `Notification`, `Terminal`, `Card`, ...), so a later section adds a scene, not a drawing system. Changes use the reveal mask; reduced motion swaps.
- Tests: every registry row has a scene or is marked text only; the preview follows an unsaved value; nothing is written by hovering.
- Done when: screenshots of four scenes in both themes are in the baselines.

Decisions (48.2):
- The scenes are the registry's `Part`; `Text` and `Sound` rows have no picture.
- When a setting takes effect is named in `preview.rs`, only for those not at once.
- The pointer's row stays previewed until the pointer leaves the rows and the preview, so that its Play button can be reached.
- The `sounds` switch plays the permission sound.
- Before anything is pointed at, focused or changed, the preview says to point at a setting.

Left for 49.1:

- Under 1,100 px, clicking a field in a row below the focused one closes the preview above on mouse-down, so the field moves under the pointer (`settings_view.rs`, `settings-preview-under`).
- No test for the under-row preview, focus after Remove, or the side list scroll.
