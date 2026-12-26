# Decision tree

Stage: planned. 028 to 036 were decided by the planner; 037 waits for the owner and has a safe default; 038 was decided by the owner.

Input for 007 to 010 (UX agents, 2026-12-25): boxes Pictures, Changed, Numbers, Notes, Parts, Cost and checks, empty ones not drawn; one column at 460 px, two in a wide view of about 960 px grown from the card; a picture opens large with a divider between before and after; agent text and Kiln facts look different; cost beside the usual cost of finished Tickets here, never a score; "Save as page" on request plus a setting for finished Ghost trees, off by default; Kiln already collects page pairs.

| # | Decision | Depends on | State |
| --- | --- | --- | --- |
| 001 | What a Ghost loads: hooks, skills, plugins, CLAUDE.md (conflicts with 57.2, answers card 01a2a8e8) | | decided |
| 002 | Who writes a Session card | | decided |
| 003 | Which Sessions get a Session card | | decided (delegated) |
| 004 | Catch up: remove or rework | | decided |
| 005 | When an old Decision card leaves the inbox | | decided |
| 006 | Ghosts in repositories with committed hooks (card 01a2a919) | 001 | decided |
| 007 | Session card layout, boxes, size, enlarging pictures | 002 | decided |
| 008 | How before and after pictures are made | 002 | decided |
| 009 | Report when a whole Ticket tree is done: card, HTML or none | 002, 003 | decided |
| 010 | Do Decision cards get the same new look | 007 | decided |
| 011 | Ghost model: selector, default, per stage | 001 | decided |
| 012 | Ghosts on/off in the panel, top bar button always available | | decided |
| 013 | Panel widths: 50% cap, even split, narrow windows, long diff lines | 004 | decided |
| 014 | Start box layout and account names | | decided (delegated) |
| 015 | Status bar: one inbox button, the Session item, size, wider limit bars | 004, 005 | decided |
| 016 | Usage panel: what replaces the per-Session rows, columns | | decided |
| 017 | Top bar: drag order, right-click menus | 004, 012 | decided |
| 018 | Which minors are in | 004 | decided |
| 019 | Speed: ADR-0026, further levers, target, coverage | | decided |
| 020 | How agents report issues, and where it is kept | | decided |
| 021 | Planning notes for this repository | | decided |
| 022 | Button to jump to the bottom of a terminal (owner, round 3) | | decided |
| 023 | A parent's agent-ready label covers its sub-Tickets | | decided |
| 024 | The hard label picks a stronger model | 011 | decided |
| 025 | Kit agents with the same name as the owner's | 001 | decided |
| 026 | Speed target (in 019) | | decided |
| 027 | What the "leave my hooks out" switch does, as Claude Code cannot leave out only the hooks | 001 | decided |
| 028 | Place of the marks in the Session bar |  | decided (planner) |
| 029 | Limits of a result and its pictures | 002, 008 | decided (planner) |
| 030 | How a yes on a parent reaches its tree | 023 | decided (planner) |
| 031 | Stored review model | 011 | decided (planner) |
| 032 | Exact width rules | 013 | decided (planner) |
| 033 | Details of the bars and the start box | 014, 015, 017 | decided (planner) |
| 034 | What the usage panel counts | 016 | decided (planner) |
| 035 | When a result card appears, settles and counts | 003, 005 | decided (planner) |
| 036 | How rtk is measured | 019 | decided (planner) |
| 037 | Settings a run changed itself | 001, 006 | open, non-blocking, with a default |
| 038 | A covered sub-Ticket can be switched off | 030 | decided |

Facts found by the main session:
- Haiku runs in auto mode: a run of `claude -p --model haiku --permission-mode auto` reported `permissionMode` auto and ran a shell command, no refusal (2026-12-25).
- The two buttons that open cards are the "needs you" text and the inbox icon (`crates/app/src/ticker.rs`). "Session" is a separate item for the focused terminal.
- The 58.2 chain fix is on main (56ed49f); the audit in findings/05 calls it open and is wrong there.
