# 017: Top bar buttons can be moved, hidden and set in place
**Status:** decided
**Decision:** Top bar buttons are reordered by dragging; the order and what is hidden are saved. A right-click on the empty bar lists every button with a check mark. A right-click on a button, on the top bar or the status bar, shows Hide, that item's own settings, then the same list. Settings has the same choices, so a hidden button can always come back. The Settings button cannot be hidden, and what needs the user cannot be hidden on the status bar. The menu key does what the right-click does.
**Why:** Owner, first message: "People should be able to re-order the buttons on the top by just dragging them. Right click the top bar should show things to disable... Their specific settings for them if we right-click so users don't need to also go into the settings."
**Rejected:** Settings only.
**Affects:** SPEC.md R-B1 to R-B3; app.rs top bar moves into its own module.
