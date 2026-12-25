# SP-19 notes

- Removed: `PanelTarget::CatchUp`, `brief_panel.rs`, core `catchup/`, `kiln catchup`, `Settings::summary_command`, `Dirs::catchup_file`.
- `PanelTarget` no longer derives `Default`; `CardsPanel` starts on `Cards(All)` as before.
- The top bar has no Catch up button (SP-23 orders the rest).
- Left as history: `docs/PHASES.md`, `docs/UI-OVERHAUL.md`, `docs/next-round.md` still mention Catch-up.
- An old `summary_command` is kept in `Settings::extra` and written back.
- Corrected: `kiln_has_no_catchup_command` expects exit 1, not 2 (bad usage exits 1, `docs/CLI.md`).
