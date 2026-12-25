# SP-30 notes

- An icon Kiln draws needs an SVG in `crates/app/src/assets.rs`, else it renders blank; SP-30 added `arrow-down`, which its Files list did not name.
- The jump button occludes, so a wheel turn over its 28 px does not scroll the terminal.
- Issue: `rtk` cuts `git diff` at 80 lines; read a diff with `rtk proxy git diff`.
