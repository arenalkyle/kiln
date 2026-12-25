# 022: A small button jumps to the bottom of a terminal
**Status:** decided
**Decision:** While a terminal is scrolled up, a small round arrow button shows at the bottom right, above the pinned prompt and beside the scrollbar. It marks new output that arrived since. A click jumps to the bottom and the button goes; the terminal keeps the keyboard. In a full-screen program that keeps its own history it is not shown, because Kiln does not know the position there.
**Why:** Owner, round 3: "a way to jump to the bottom of the screen / claude session, so we get fixed back to the session's bottom. Small button that appears when we are scrolling."
**Rejected:** none asked.
**Affects:** SPEC.md R-T1; crates/app/src/terminal_view.rs.
