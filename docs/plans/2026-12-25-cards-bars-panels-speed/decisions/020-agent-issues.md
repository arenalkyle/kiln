# 020: Agents report issues, and the reports become fixes
**Status:** decided
**Decision:** Every agent ends its report with an Issues block: what blocked or slowed it, CI and build ideas, what made the code hard to find, and anything it rebuilt that a script, skill or hook should do. They are collected in the plan's findings/AGENT-ISSUES.md with a count. What is reported twice becomes work in the same plan: a script, a better skill or hook, a map entry in docs/ARCHITECTURE.md, or a code fix. Each fix is measured where it can be, and speed-tracking.html shows the issue, what was done and the gain, in a list at the top. The rule goes into CLAUDE.md and the agent briefs, so it holds for every later plan.
**Why:** Owner, round 4: 4a, "always need to be self-improving and making these improvmeents very noticeable for me and other agents. scripts, skill enhancements, hooks, fixing anything and everything."
**Rejected:** A card for each repeat; a list for the next plan.
**Affects:** SPEC.md R-A1, R-A2; CLAUDE.md, docs/phases/README.md. Changes to the owner's own Claude settings or global skills are proposed on a card, not made.
