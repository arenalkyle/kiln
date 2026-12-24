# Phase 49: New settings

## 49.1 Look, shell, status bar items, hidden keys (builder)
- Files: `settings_view/sections/{general,claude,terminal,status_bar,tickets,reviewer}.rs`, `crates/app/src/tokens.rs`, `status_bar_model.rs`, `ticker.rs`, `crates/app/src/terminal_area/launch.rs`, `docs/USER_GUIDE.md`.
- **Theme:** System, Light, Dark. It applies on Save, to all windows, terminals included. System follows a change while Kiln runs.
- **Shell:** the system's default, the ones found on this PC, or a command. New terminals only. A shell that is not there gives an error on Save.
- **Status bar items:** a switch for each: 5h, 7d, spend, cost today, tokens, model, context, cache time, lines, check button, activity button, running processes. "Needs you" and the card button cannot be switched off.
- **Now only in the settings file:** summary command, browser tool command, how long finished Tickets are kept, review timeout: a row each, with the same limits as the file.
- No default folder, account, model or permission mode: a new Session follows the focused terminal (52.1), and Claude keeps its own defaults.
- Tests: hidden items are left out of `fit`; a hidden item does not break the group rules; theme change with an open dialog.
- Done when: every key of `settings.toml` that is not a list of folders or repositories can be changed in the page.

### Decisions (49.1)

- Theme is in General; terminals stay dark in every theme (UI-OVERHAUL, 16.2).
- A shell given without arguments gets those of the system's shell (`-NoLogo`, `-l`).
- The shell is checked on Save only, by its program: a file, or a name on `PATH`.
- The focused Session's cost has no switch of its own and always shows.

## 49.2 Editable shortcuts (builder)
- Files: `settings_view/sections/shortcuts.rs`, `crates/app/src/terminal_area/keymap.rs`, new `crates/core/src/shortcuts.rs`, `docs/FORMATS.md`, `docs/USER_GUIDE.md`.
- Every row of `KEYMAP`, grouped, with its keys for this system. Press **Change**, then the keys; Esc cancels. Reset per row and for all.
- Saved in `[shortcuts]` by a stable action name, only where it differs from the default. A default that changes in a later Kiln reaches everybody who did not change it.
- Refused, with the reason: a key alone that types text, Ctrl+C, Ctrl+D and Ctrl+Z, and keys the system keeps. A clash with another action offers to swap them. A key that a terminal program uses gets a note, not a refusal.
- It applies on Save, without a restart. Tooltips and menus show the current keys.
- Check first: that GPUI 0.3.0 can replace bindings at run time. If not: say "after a restart" in the footer.
- Tests: parse and print of keys on the three systems; clash and swap; unknown action kept; a saved key wins over the default in a terminal, a file tab and a card.

### Decisions (49.2)

- Check first passed: GPUI 0.3.0 rebinds at run time (`clear_key_bindings`, then every other binding is put back), so no restart note.
- Kiln's keys that are not in `KEYMAP` (Settings, Quit, Ctrl+1 to 9, quick-open, save, copy) are refused, not swapped.
- A saved key wins: an action whose default another one has taken shows "None".
- Reset of one action asks to swap when its default is in use.
- The keys of the list are taken only while its row has the focus.
- No tooltip or menu showed a changeable key, so none needed changing.
