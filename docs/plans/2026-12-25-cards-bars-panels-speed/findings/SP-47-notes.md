# SP-47 notes
- Token median: 1.44 M weighted, n 47 sub-plans (two still running), 5 build sessions, `speed/token_measure.py` with the sub-phase pattern `SP-\d\d`; 21% under 1.82 M, target 0.91 M missed. 97.59 M weighted in all, 11.74 M of it cache rebuilds.
- CI median: n 0, no green `ci` run on a ready pull request since SP-15. Draft runs, for information: 51823492344 (440 s), 51863359113 (392 s).
- The artifact step was replaced: `docs/overview.html` is updated, nothing is published. Its status bar card button opens the cards panel, as Catch up is gone.
- Rows of `06x-to-run-1.md`: 20 is replaced by `docs/overview.html`; 21 is closed as the owner's list itself; 22 is closed as decided (023, 024, 025).
- `kiln comment` added the pointer to Ticket kiln-1; it cannot edit the body, which still names the old page.
- The decision card text in the user guide was written from SP-45's sub-plan and `docs/UI.md` before it landed.
- Row 33 of `06x-to-run-1.md` has only its title; the manual check reads it as the stack's push order.
- Minor: the Result card checks under the older Phase heading in `MANUAL-CHECKS.md` still name the "info" chip.
