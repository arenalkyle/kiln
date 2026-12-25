# rtk measured against Kiln's output trimming (SP-17, 2026-12-25)

## How it was measured

- Script: `.github/scripts/measure-trim.py`. Local run on a Windows PC, rtk 0.48.0, one run per command, `--rev 260f0c2`.
- Ten fixed commands through Git Bash. Variants: raw; `rtk <command>`; raw through `kiln-hook`; `rtk` output through `kiln-hook`. Hook limit: 8000 characters. A non-zero exit would keep its full figure; all ten exited 0.
- Tokens are characters (stdout plus stderr) divided by four.
- Seconds are command time, plus the hook's time in the Kiln columns. The PC was busy with other builds (about 96% CPU) and ran this at BelowNormal priority: treat them as rough. The two cargo commands were run once first.
- Transcript totals: this repository's Claude Code transcripts, sub-agents included (649 files, the measuring session among them). Totals only.

## Commands

| Command | raw tokens | raw s | rtk tokens | rtk s | Kiln tokens | Kiln s | both tokens | both s |
|---|---|---|---|---|---|---|---|---|
| `git status` | 15 | 0.97 | 10 | 1.56 | 15 | 1.49 | 10 | 2.03 |
| `git log -n 200 <rev>` | 13500 | 1.35 | 5927 | 1.23 | 1282 | 1.57 | 1960 | 1.59 |
| `git log --stat -n 40 <rev>` | 7758 | 1.41 | 7758 | 1.88 | 1082 | 1.77 | 1082 | 2.22 |
| `git diff <rev>~20 <rev>` | 2157888 | 1.36 | 18097 | 2.45 | 1899 | 3.52 | 1858 | 2.55 |
| `ls -R crates` | 2500 | 0.43 | 126 | 4.33 | 453 | 0.57 | 126 | 4.39 |
| `find crates -name "*.rs"` | 3274 | 0.32 | 223 | 0.31 | 672 | 0.42 | 223 | 0.38 |
| `grep -rn "pub fn " crates/core/src` | 22641 | 0.26 | 4136 | 0.45 | 1963 | 0.38 | 1962 | 0.56 |
| `cat crates/core/src/settings.rs` | 11026 | 0.36 | 11026 | 0.72 | 1989 | 0.47 | 1989 | 0.81 |
| `cargo clippy -p kiln-core --all-targets -j 4` | 31 | 5.69 | 7 | 4.12 | 31 | 6.00 | 7 | 4.29 |
| `cargo nextest run -p kiln-core -j 4` | 30687 | 339.17 | 12 | 292.66 | 969 | 339.32 | 12 | 292.89 |
| Total | 2249320 | 351.32 | 47322 | 309.70 | 10355 | 355.50 | 9229 | 311.72 |
| Total without `git diff` | 91432 | 349.96 | 29225 | 307.25 | 8456 | 351.98 | 7371 | 309.17 |

## Transcripts

| Calls | with `rtk` | without `rtk` |
|---|---|---|
| Calls | 159 | 13848 |
| Refused | 2 (1.26%) | 260 (1.88%) |
| Failed | 8 (5.03%) | 448 (3.24%) |
| Repeated | 1 (0.63%) | 350 (2.53%) |
| Median seconds, call to result | 1.39 | 1.13 |

| Refusal string | Found |
|---|---|
| Permission for this action was denied | 5 |
| Permission for this command was denied | 6 |
| Permission to use | 0 |
| requires approval | 0 |
| The user doesn't want to proceed with this tool use | 3 |
| a hook changed this call's input after auto mode reviewed it | 115 |
| auto mode classifier gave no verdict (other) | 133 |

## Reading the figures

- "with `rtk`" means the command starts with `rtk`. 2129 calls "without" name `rtk` later, and the `rtk` hook rewrites unprefixed commands, so the two columns do not separate use of `rtk` from no use. The with-`rtk` group is also small.
- A separate count found `rtk` in the rewritten input of every "a hook changed this call's input" refusal. That is 115 of the 262 refusals.
- With Kiln's trimming already on, adding `rtk` saves 1126 tokens of 10355 (11%), from `ls`, `find`, `cargo` and `git status`. On `git log -n 200` it costs 678 more.
- Without Kiln's trimming, `rtk` leaves 47322 of 2249320 tokens; without the large `git diff`, 29225 of 91432.
- Not measured: Claude Code's own cap on long tool output, so the raw figures overstate what reaches the model; what each trimmed output loses; `rtk read`, which the hook runs in place of `cat` (`rtk cat` printed the whole file).

## Recommendation

**Limit `rtk`.** Remove its automatic rewrite hook and keep the program for typed use where it is clearly smaller than Kiln's trimming (`cargo nextest run`, `cargo clippy`, `ls -R`, `find`). Rely on Kiln's trimming in Kiln's terminals.

In the owner's settings this would mean: take the `rtk` entry out of the `PreToolUse` hooks in the Claude Code user settings, and change the instruction to prefix every supported command with `rtk` to name only those commands. Outside Kiln's terminals nothing would then trim the other commands. No setting was changed.
