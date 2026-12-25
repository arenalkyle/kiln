# SP-15 notes
- Reference run 51721934667: wall 301 s; tests run: Windows 1713, Ubuntu 1715, macOS 589+573+552 = 1714. Before/after runs: not done, ids and figures to be added.
- Shard kind `hash`: predicted summed test seconds per shard 179/268/228 (`slice` 185/286/215, old `count` 192/311/183); 10 macOS-only tests (11 s) are left out of the first two.
- Push base `db467ec` to `ci/speed-before` and this change to `ci/speed-after`, one run at a time (a newer run on a ref cancels the older).
- Per branch run `gh workflow run ci.yml --ref <branch>` twice; the second is the warm one. A manual run includes the macOS tests.
- Times: `gh api repos/{owner}/{repo}/actions/runs/<id>/jobs`. Also `gh workflow run spike.yml --ref ci/speed-after`.
- Accept: warm after wall below warm before; start of `test (windows-latest)` to end of `smoke (windows-latest)` 240 s or less.
- Counts (nextest Summary): Windows and Ubuntu not below before; macOS shard sum at least 1714 and at least the before sum.
- If the Windows path is longer than before or over 240 s: restore the separate build job, keep `hash` and the cap, report the figures.
- Minor: the Windows branch in the `test` job's `runs-on` is unreachable. Fork Windows runs start once with a cold rust-cache, as the job id changed.
