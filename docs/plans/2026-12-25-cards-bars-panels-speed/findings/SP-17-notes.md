# SP-17 notes
- Figures and the recommendation (limit `rtk`): `findings/SP-17-rtk.md`. The page has the `Command output` area.
- Rerun: `measure-trim.py --hook <kiln-hook> --rev <commit> --transcripts <dir>`; the cargo commands take minutes.
- Owner said yes on 2026-12-25: the `rtk` rewrite hook was removed and typed `rtk` is enforced by a check.
- Open: call rows on the page are percentages (the two groups differ in size); `updated` was not changed.
- Minor: failing commands were not measured, and Kiln does not trim them.
- Minor: the recommendation should cite the 115 of 262 refusals.
- Minor: the script cannot repeat that 115 of 262 count.
- Minor: `measure-trim.py:142` can pick WSL's `bash.exe` instead of Git Bash.
