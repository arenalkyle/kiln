# Phase 56: A model for each job, and proof of savings

Measured the same week: sub-agents were 78% of the cost and nearly all ran on Sonnet. A general sub-agent started at about 42,000 tokens. The user's own lean agents, set up on 2026-12-23, start at about 6,200 (Haiku) and 12,000 (Sonnet).

## 56.1 What Kiln brings to a Session (builder)
- Files: new `crates/core/src/kit.rs`, new folder `crates/core/kit/` (the plugin's text files), `crates/core/src/session/launch.rs`, `crates/core/src/primer.rs`, `docs/FORMATS.md`, `docs/USER_GUIDE.md`.
- Kiln carries a small Claude Code plugin, the **Kit**, writes it to `<local app data>/kit/<version>/` and passes it with `--plugin-dir` to the Sessions it starts. Nothing is installed in the user's Claude setup; Claude outside Kiln does not change. `claude` typed by hand has no Kit, as it has no Kiln settings today.
- In it:
  - Agents `finder`, `runner`, `builder`, `reviewer`: only the tools they need, short report forms, small edits instead of rewriting files by script, low effort for the first two. Model from `[models]`. An agent of the same name that the user or project has wins.
  - The skill `ghost` (57.2), only for Ghosts.
- The Primer gets at most three lines: use these agents rather than a general one; report repeated work with `kiln propose`; keep reports short.
- **Improving it:** the files are versioned with Kiln and reviewed like code. The user can edit a copy (`<Workspace>/.kiln/kit/<file>`, which wins over Kiln's own); after an update that changes the same file, a card shows both. A finding from a retro reaches other users only through a pull request to Kiln.
- Tokens section rows (55.2 draws them): a model for each job. "Hard" is for Tickets the user marks, or whose like scored 4.0 or more (61.2).
- Check first: the names plugin agents get (`kiln:finder`?), so the Primer names them right; that `model` and `effort` in a plugin's agents are honoured; the startup size with the Kit, which may not grow by more than 500 tokens.
- Tests: the written Kit is byte for byte what the build holds; override order; an edited file survives an update; a broken override is reported and Kiln's own is used.

## 56.2 Did it save anything (builder)
- Files: new `crates/core/src/savings.rs`, `crates/app/src/usage_panel.rs`, `crates/cli/src/usage.rs`, `docs/CLI.md`.
- `[savings]` marks in local app data: a date and a name for each change that should save tokens. Kiln sets one when a switch of the Tokens section, a model per job or a Kit version changes, or a proposal is saved; `kiln usage mark "..."` sets one by hand.
- For a mark: cost and tokens per finished Ticket and per Session, before and after, compared only within the same difficulty (61.2, rounded to whole numbers) and project. Output, stored and re-read context apart.
- It says "not enough yet" under 5 on either side, and shows the number of Tickets always. Never a percentage without them. It says that the work differs, so this is a hint, not a measurement.
- Prices: a small table in the source with its date; an unknown model has tokens and no cost.
- In the usage table a part "Changes"; `kiln usage savings --json`.
- Tests: fixed records with known results; few Tickets; a mark during a running Ticket leaves that one out.
