# SP-44 notes

- `kiln_core::result_page`: `html`, `page_name`, `save_page`, `tree_pages`. `html` does not use its `ws` argument; pictures resolve from `card.workspace`.
- The poll calls `tree_pages` before it reads the cards; a tree card keeps `meta.page` over rebuilds, as they start from the old `meta`.
- A card merged into after its page was written gets no second page.
- ADR-0027 does not name `.kiln/pages/`; only the sub-plan and `docs/FORMATS.md` do.
- No e2e screenshot shows a result card or the Ghosts settings page, so no baseline changed and nobody has seen the button or the switch drawn.
- The button, the save dialog, the switch and the poll call have no test of their own.
