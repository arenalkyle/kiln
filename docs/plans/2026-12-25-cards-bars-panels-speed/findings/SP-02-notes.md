# SP-02 notes
- `ghost::pr_of(&State, &Run) -> Option<(u64, &str)>`: own pull request, else that of the run named by `with`. `ghost list` and the app rows use it. `STOPPED_META` = `ghost-stopped`: card on a stopped sibling's run; `yes` resumes it and takes back the stop, `no` fails it. In `next`, an answered card is taken in before a stop. Only a `Go` answer to a `ghost-stopped` card clears `stopped`.
- Row 30 closed: steps of one group never run together, `open_pr` pushes only when `reviewed == tip`, and review starts at the branch's start. Rows 29, 31, 32, 34 fixed with tests in `crates/core/tests/ghost_pr.rs`. Row 33 has no step; goes to SP-47's owner list.
- Minor: followers show no PR URL in `graph_tree.rs:92` and `phone/api.rs:578`.
- Minor: `find` picks a merged head by Ticket ID, not the newest; the rebase does not move the worktree record's base (`ghost/mod.rs:395`; `restack` too).
- Minor: a crash mid-stop leaves the group waiting with no card; "Go on." replaces the failure text when a stopped Fix step resumes.
- Minor: `late` can wrongly reopen a merged follower after its branch is rewritten.
- Minor: a late follower keeps `below`.
- Minor (older than SP-02, needs a later sub-plan): a leader's commits pushed after an unseen merge can be lost when `clean_up` deletes the remote branch.
- Minor: if someone else added to the branch, a later pull request can list squashed commits again.
