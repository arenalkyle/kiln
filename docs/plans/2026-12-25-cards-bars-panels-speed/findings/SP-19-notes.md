# SP-19 notes

- Removed: `PanelTarget::CatchUp`, `brief_panel.rs`, core `catchup/`, `kiln catchup`, `Settings::summary_command`, `Dirs::catchup_file`.
- `PanelTarget` no longer derives `Default`; `CardsPanel` starts on `Cards(All)` as before.
- The top bar has no Catch up button (SP-23 orders the rest).
- Left as history: `docs/PHASES.md`, `docs/UI-OVERHAUL.md`, `docs/next-round.md` still mention Catch-up.
- An old `summary_command` is kept in `Settings::extra` and written back.
- Corrected: `kiln_has_no_catchup_command` expects exit 1, not 2 (bad usage exits 1, `docs/CLI.md`).
- Re-recorded 41 in `crates/app/e2e/linux` (top bar and card panel tab only): activity-feed, card-{agent,finding,resolved}[-light], cards-panel, checks-log, diff-sidebar, file-{below,beside,editor,preview}, find, light-theme, live-card-{finished,waiting,working}[-light], main-empty, page-shots-{grown,small}[-light], quick-create, scrollbar, search-box[-light], session-bar, split-diff[-light], status-bar[-narrow], ticket-timeline, todo, waiting[-light], warnings. Same names still stale in `crates/app/e2e/macos` (record from CI artifacts).
- Stale README images in `docs/screenshots`: `diff-sidebar-macos`, `todo-macos`, `cards-panel-macos` (other `-macos` and `-linux` copies of the names above are stale too).
- Bless (Linux, never in CI): `KILN_E2E_BLESS=1 cargo nextest run -p kiln-app -E 'test(=<failing test>)|...'` in a private `/tmp`; keep only images that had pixel differences.
