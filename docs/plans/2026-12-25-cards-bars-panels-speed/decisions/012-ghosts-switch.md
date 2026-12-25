# 012: Ghosts can be switched on where they are shown
**Status:** decided
**Decision:** The Ghosts button on the top bar is shown or hidden like every other button, whether Ghosts are on or off. The panel's header has the on/off switch, the same setting as in Settings. While a Ghost works, the button shows a small moving mark and the number at work, still with reduced motion. Switching off starts nothing new and lets the running step end; stopping at once stays the Stop all button.
**Why:** Owner, first message: "turn Ghosts to appear on the top bar in my settings", "an on/off button with the Ghosts sidebar that appears so I can dispatch", "a little icon or something showing when it's being worked on".
**Rejected:** The button only while Ghosts are on, as today.
**Affects:** SPEC.md R-G4, R-G5; app.rs, ghosts_panel.rs.
