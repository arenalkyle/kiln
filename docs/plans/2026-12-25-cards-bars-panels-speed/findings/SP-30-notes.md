# SP-30 notes

- An icon Kiln draws needs an SVG in `crates/app/src/assets.rs`, else it renders blank; SP-30 added `arrow-down`, which its Files list did not name.
- Changed screenshots: `crates/app/e2e/linux/scrollbar.png` (re-recorded), `crates/app/e2e/macos/scrollbar.png` (stale, not yet recorded).
- macOS golden: after a push that runs CI, `gh run download <run-id> -p 'e2e-macOS-*'`, look at `scrollbar.png`, copy it to `crates/app/e2e/macos/`, commit. On a Mac: `KILN_E2E_BLESS=1`.
- Issue: `rtk` cuts `git diff` at 80 lines; read a diff with `rtk proxy git diff`.
