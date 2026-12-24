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

Checked (56.1, Claude Code 2.1.358, `claude -p` in a throwaway repository):
- A plugin's agents are named `kiln:finder` and so on; a project's `finder` exists beside `kiln:finder`.
- `model` and `effort` of a plugin's agents are honoured (a `sonnet` agent under a `haiku` parent ran on Sonnet; `low` and `high` reached the request), also with `CLAUDE_CODE_SUBAGENT_MODEL` set. A `model` the parent passes to the Agent tool wins.
- The first request grew by 228 tokens with the four agents (25,268 to 25,496), without the Primer's three lines.

Decisions (56.1):
- An agent whose name the user or project has is left out of the written Kit, so theirs is the only one.
- Only agent files can be replaced by a copy, not the manifest ([ADR-0025](../adr/0025-kit-copies.md)).
- The `ghost` skill stays out of the Kit: a Ghost's step already appends its text, and no copy replaces it.
- A changed or omitted file puts the Kit in `<version>-<hash>/`, so Sessions do not overwrite each other's.
- A broken copy shows in the window's notice line.

Not in 56.1: `[models] hard` is not used yet; the plan does not say how a Ticket is marked hard.

## 56.2 Did it save anything (builder)
- Files: new `crates/core/src/savings.rs`, `crates/app/src/usage_panel.rs`, `crates/cli/src/usage.rs`, `docs/CLI.md`.
- `[savings]` marks in local app data: a date and a name for each change that should save tokens. Kiln sets one when a switch of the Tokens section, a model per job or a Kit version changes, or a proposal is saved; `kiln usage mark "..."` sets one by hand.
- For a mark: cost and tokens per finished Ticket and per Session, before and after, compared only within the same difficulty (61.2, rounded to whole numbers) and project. Output, stored and re-read context apart.
- It says "not enough yet" under 5 on either side, and shows the number of Tickets always. Never a percentage without them. It says that the work differs, so this is a hint, not a measurement.
- Prices: a small table in the source with its date; an unknown model has tokens and no cost.
- In the usage table a part "Changes"; `kiln usage savings --json`.
- Tests: fixed records with known results; few Tickets; a mark during a running Ticket leaves that one out.

Decisions (56.2):
- Marks are `[[savings]]` in `savings.toml`. Changes are noticed when the Settings page saves and when a Claude Session starts.
- "Switches" are the Tokens section's switches (trimming), not its limits. The Kit version is Kiln's own.
- A project is the repository of a Session's folder, as for retro patterns. A Ticket is in the one that took most of its tokens.
- Before is all finished work up to the mark, after all work started since; later marks do not end it.
- Stored is input and cache writes. No percentages are shown.
- Tokens are the retro record's, or the usage record's when that has counted more (cache writes then at the 5-minute price). The price table is the retro's.
