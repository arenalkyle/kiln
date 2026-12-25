# SP-22 notes

- `start_box::parts::BOUNDS` (test only): "box", "search", "go", "folders", "accounts". Test accessors: `focused`, `signed_in`, `signing`, `folders_scrolled`; `pick(id)` is what an account click runs.
- `start_box::bind_keys` is called from `terminal_area::bind_keys`. The box's Tab ring is its own; the folder pins are not in it.
- The login of every account is checked at `open`; `check_login` takes the account.
- `account_mark` marks agent terminals only: test a shell's account by `spec().env` (`CLAUDE_CONFIG_DIR`).
- gpui 0.3.0 scroll input in tests is `PlatformInput::Scroll(ScrollEvent)`; `HeadlessAppContext` has no resize, so use `Harness::sized`.
- No screenshot baseline draws the box.
- Chosen here, unsettled by the spec: equal halves in two columns; the half-height cap applies only when accounts are listed; the focus ring shows however the list got focus.
