# Phase 54: Skill, hook and script cards, and mock-ups

[ADR-0022](../adr/0022-saving-skills-and-hooks.md). An agent or a retro notices repeated work and proposes a Skill, a hook or a Script. Nothing is saved before the user has seen all of it.

## 54.1 Proposals in core (builder)
- Files: new `crates/core/src/proposals.rs` and `proposals/{skill,hook}.rs`, `crates/core/src/scripts/card.rs`, new `crates/cli/src/propose.rs`, `docs/FORMATS.md`, `docs/CLI.md`.
- `kiln propose skill|hook|script --file <draft> --why "..."`: checks the draft and raises a card. Limits are refused with the measured length, as `kiln decide` does. A second proposal for the same thing adds its evidence to the open card.
- **Skill:** a `SKILL.md` with name and description, at most 8 KiB, plain files only.
- **Hook:** event, matcher and command, plus the script it runs, at most 8 KiB. The card says in words when it runs and that it runs without asking.
- The card stores the draft's path and its SHA-256. Showing and saving both check it, as Scripts do.
- **Saving**, to where the user chose:
  - This project: `<repository>/.claude/skills/<name>/` or `.claude/settings.json`. Not committed; the card says which files changed.
  - All projects: the first account's config folder, so every account has it.
  - `settings.json` is changed by adding one entry, everything else byte for byte the same, with a backup beside it. If it cannot be parsed, nothing is written.
  - An existing name is never overwritten: the card shows both, and the user picks a new name.
- Only the app saves, or the CLI on an interactive terminal. An agent cannot approve its own proposal.
- Refused outright: drafts with what looks like a secret, control or invisible characters.
- Undo: the resolved card can take back what it added, if the file is unchanged since.
- Tests: each refusal; a `settings.json` with comments, unknown keys or a hook of the same event; undo after a change; the draft changed between showing and saving.

### Decisions (54.1)
- The 8 KiB limit is on the draft file, so for a hook it covers the JSON with its script inline; `{script}` in the command stands for the saved path.
- A Skill draft is one `SKILL.md`; a Skill folder with more files is not taken.
- A proposed Script is a Script card (`meta.kind` `proposed`) saved to the Workspace `scripts/`; Skill and hook cards are `meta.type` `proposal` with no Ticket, so they show with Tickets off.
- "The same proposal" is a Skill's name, a hook's event, matcher, command and script, or a Script's text, per Workspace. The open card keeps its first draft.
- "This project" is the main checkout, also for a Session in a linked worktree.
- The new name for a taken one is the `text` of the answer (`--text`).
- Secrets are judged by the heuristic of Script candidates.
- Undo is `proposals::undo`; the app calls it. The CLI has no undo.
- Until 54.2 shows the draft, an open Skill or hook card offers no save in the app; "No" stays.
- A proposal of the same name from another repository gets its own card. A "No" holds for the whole Workspace.
- Secrets are looked for in a hook's decoded fields too, not only in the JSON text.
- `{script}` in quotes, or touching one, is refused: Kiln quotes the path itself.
- Saving and undo hold the lock of `kiln decide`.
- Proposed Scripts do not count toward the 3 open cards of Script candidates.
- A Session has at most 3 open proposals.
- A `SKILL.md` with `hooks:` or `allowed-tools:` is refused, as is any unindented frontmatter line that is not a plain `key:`.

### Left for 54.2
- `proposals.rs` `carry_out` uses the card loaded before the lock: reload it under the lock and refuse if it is resolved or already saved; guard the app against a double send.
- The limit of 3 open cards is skipped when a stale open card of another Session exists: skip it only when the stale card is this Session's.
- `propose.rs` (CLI) `plan_lines` ignores `plan.taken`: list the taken paths and stop before asking.
- The app offers no save for Skill or hook cards: add it only once the draft has been shown.

## 54.2 In the app, and HTML mock-ups (builder)
- Files: `crates/app/src/cards_panel/{card,evidence}.rs`, new `cards_panel/proposal.rs`, `crates/app/src/webview.rs`, `cards_model.rs`, `e2e/cards.rs`, `docs/UI.md`, `docs/USER_GUIDE.md`.
- A proposal card: tag; what it would save you in one sentence; how often it was seen, with a line per Session; the full text, open and scrolling, never cut; **Save for this project**, **Save for all projects**, **No**. The save buttons are on once the text was on screen to its end. "No" keeps the same proposal from coming back.
- A hook's command stands apart, in the amber of warnings, with "Runs by itself" beside it.
- `kiln decide --mock <file.html>`: evidence of the kind "mock-up". The card shows its title and **Open mock-up**, which opens it in the HTML helper window ([ADR-0003](../adr/0003-phase-1-gate-keep-gpui.md)). It stays out of the card: no webview is embedded.
- The helper window for mock-ups has no network and no access to files but its own folder. Check first how `webview.rs` limits this today, and that the mock-up cannot reach Kiln.
- Mermaid in a card's evidence draws with the diagram code of 41.2.
- Tests: buttons before and after the end is reached; keyboard scrolling counts; a mock-up asking for the network gets nothing.

### Decisions (54.2)
- The draft box shows both places a proposal can be saved to; the same text is not repeated.
- The box is 280 px high; up, down, page up and page down scroll it while the card has the focus. There is no jump to the end.
- Proposed Scripts follow the same rule as Skills and hooks: save only after the end was on screen. Script candidate cards are unchanged.
- Proposal cards keep **Later**.
- A mock-up sits in the evidence fold. It is an `.html` or `.htm` file of at most 2 MB, titled by its `<title>`, else its file name.
- The mock-up is served over its own scheme with a content policy; Windows and Linux also get a proxy that leads nowhere. macOS has no proxy, so there its scripts are off until a test on a Mac shows a safe way to run them. Links and junctions in the folder are not followed.
- A resolved card lists what it saved and offers Undo; an undone card says "Taken back."
- `kiln cards resolve` with a taken name stops before asking and says to use `--text`.
