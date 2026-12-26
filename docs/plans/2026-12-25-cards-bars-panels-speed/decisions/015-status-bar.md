# 015: One card button, one size, wider limit bars
**Status:** decided
**Decision:** The status bar has one card button: the inbox icon and, in the same box, the text or number of what needs the user. One press anywhere on it opens the cards. The Session item goes. The bar has one size, 11 to 18 px of text, default as today: dragging its top edge or the setting changes text, icons, height and the 5h and 7d bars together. Those two bars are 72 px wide at the default size, twice as wide as now.
**Why:** Owner, first message: "all being part of a single button that is unified", "Session button there is useless", bars "a little larger in width"; round 4: 2a.
**Rejected:** Separate height and font size; no dragging.
**Affects:** SPEC.md R-B4 to R-B6; ticker.rs, status_bar_model.rs. The live view of a Session stays reachable from the Session bar's menu.
