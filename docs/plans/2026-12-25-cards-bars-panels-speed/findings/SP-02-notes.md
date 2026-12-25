# SP-02 notes
- `ghost::pr_of(&State, &Run) -> Option<(u64, &str)>`: own pull request, else that of the run named by `with`. `ghost list` and the app rows use it.
- `STOPPED_META` = `ghost-stopped`: card on a stopped sibling's run; `yes` resumes it and takes back the stop, `no` fails it.
- In `next`, an answered card is taken in before a stop. A `Go` answer on a stopped run clears `stopped`, whatever the card.
- Row 30 closed: steps of one group never run together, `open_pr` pushes only when `reviewed == tip`, and review starts at the branch's start.
- Rows 29, 31, 32, 34 fixed with tests in `crates/core/tests/ghost_pr.rs`. Row 33 (trial, not checkable) is in no SP-02 step.
