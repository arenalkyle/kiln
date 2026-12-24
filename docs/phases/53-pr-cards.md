# Phase 53: Card labels and PR cards

Agent text stays plain typed fields ([ADR-0014](../adr/0014-agents-raise-decision-cards.md)).

## 53.1 Labels and the PR card in core (builder)
- Files: `crates/core/src/cards.rs`, new `crates/core/src/pr_card.rs`, new `crates/core/src/github.rs`, `crates/core/src/decide.rs`, `crates/cli/src/decide.rs`, `crates/cli/src/cards.rs`, `docs/FORMATS.md` ("Cards"), `docs/CLI.md`.
- `Card::label`, optional: `decision`, `pr`, `finding`, `script`, `skill`, `hook`, `result`. Old cards get theirs from what they are. `CardKind` stays Decision and Info. An unknown label shows as "Decision".
- `kiln decide --label` takes `decision`, `skill`, `hook` and `script`; the others are Kiln's own.
- A PR card's facts, stored as typed fields and as small as they go: repository, number, title, base branch, head commit, lines added and removed, files changed, check counts, before and after pictures as paths. Pictures are never copied into `cards.jsonl`.
- `github.rs`: a trait over the `gh` command: view, checks, create, edit base, merge, close. Every call has a time limit and gives typed errors: not installed, not signed in, no access, not found. Kiln stores no token.
- Card actions `Merge`, `Discard`, `Chat`:
  - Merge: `gh pr merge` with the method of the repository's settings and `--match-head-commit`, so what is merged is what was shown. A commit pushed since: the card says so and shows the new state instead.
  - Discard: closes the pull request, keeps the branch.
  - Chat resolves nothing.
- The result goes on the card: merged, closed, or the error in GitHub's words.
- Tests: with a fake `gh`: each action, each error, a moved head, a pull request merged elsewhere; old and new card logs both ways.

## 53.2 The PR card's look (builder)
- Files: `crates/app/src/cards_panel.rs`, `cards_panel/{card,evidence,answer}.rs`, new `cards_panel/pr.rs`, `cards_model.rs`, `e2e/cards.rs`, `docs/UI.md` ("Decision cards").
- Every card has its label as a small tag with an icon before the title.
- PR card, top to bottom: tag, Session and Ticket, age; title; one sentence saying what changed; Before and After side by side (the pictures of 42.1, which grow in place); one line of checks, repository, `#number`, base branch and lines; the line saying what the chosen button does; **Merge**, **Chat**, and **Discard** set apart.
- Merge is off, with the reason in words, while checks run or fail, or GitHub says it cannot be merged. Checks refresh every 30 s while the card is on screen, and only then.
- **Chat** opens the Session in a pane beside the panel, resuming it if it has ended. The card stays, marked "In conversation", and changes in place when the agent raises it again (`kiln decide --replaces <id>`). No second chat inside the card.
- Keys: `M` merges after a second `M` or Enter, `C` chats, `L` later.
- A panel with no cards says so, and keeps its close button.
- Tests: states of the Merge button; a card replaced while text is typed keeps the text; no pictures; a narrow panel puts Before above After. Screenshots in both themes, and a manual check that asks the user to look at them.
