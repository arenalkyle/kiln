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

### Decisions (53.1)
- A card without a label: review finding, Script and PR cards keep their own, other Info cards are `result`, other Decision cards `decision`.
- The facts are the card's `meta` (`pull_request`); a changed pull request appends a `card_updated` record.
- A result is the resolution: `merge`/`merged` or `discard`/`closed`. An error is a `note` on the card, which stays open to try again.
- Core refuses Merge too while checks run or fail, or GitHub says it cannot be merged. No checks at all does not block the user's Merge.
- The merge method is the viewer's default for the repository, else the first allowed of squash, merge, rebase.
- Each `gh` call gets 30 s.
- PR cards stay visible with Tickets off, as review cards do.
- Merge and Discard on any PR card are refused whenever `KILN_SESSION` is set; Chat is allowed. Core refuses it (`answer_card`, `by_agent`); the app passes false.
- GitHub's title and `gh`'s words are cleaned of escapes and control characters, cut to 256 and 1000 characters.

## 53.2 The PR card's look (builder)
- Files: `crates/app/src/cards_panel.rs`, `cards_panel/{card,evidence,answer}.rs`, new `cards_panel/pr.rs`, `cards_model.rs`, `e2e/cards.rs`, `docs/UI.md` ("Decision cards").
- Every card has its label as a small tag with an icon before the title.
- PR card, top to bottom: tag, Session and Ticket, age; title; one sentence saying what changed; Before and After side by side (the pictures of 42.1, which grow in place); one line of checks, repository, `#number`, base branch and lines; the line saying what the chosen button does; **Merge**, **Chat**, and **Discard** set apart.
- Merge is off, with the reason in words, while checks run or fail, or GitHub says it cannot be merged. Checks refresh every 30 s while the card is on screen, and only then.
- **Chat** opens the Session in a pane beside the panel, resuming it if it has ended. The card stays, marked "In conversation", and changes in place when the agent raises it again (`kiln decide --replaces <id>`). No second chat inside the card.
- Keys: `M` merges after a second `M` or Enter, `C` chats, `L` later.
- A panel with no cards says so, and keeps its close button.
- Tests: states of the Merge button; a card replaced while text is typed keeps the text; no pictures; a narrow panel puts Before above After. Screenshots in both themes, and a manual check that asks the user to look at them.

### Decisions (53.2)
- The tag replaces the "Info" word; its words are Decision, Pull request, Finding, Script, Skill, Hook, Result.
- A click on Merge or Discard acts at once; the two presses are for the keys only. Enter alone never merges. The armed state ends with Esc, with the keyboard leaving the card, and with a new head commit.
- The line under the facts says what the button pointed at does, else Merge. A PR card also has Later.
- "On screen" is drawn in the open panel. A failed check is said on the card; the card keeps what it had.
- Chat shows a living Session's terminal as the Session bar does. An ended one is resumed in a pane beside the focused one, once per app run.
- A replaced card is followed to the open card of the same Session with the same creation time.
- The panel got a close button at the right of its tabs; it had none.
- `kiln decide --replaces` cannot replace a PR card. Whoever raises PR cards (54, 58) must update the existing card instead of raising another.
- A held key is never one of Merge's two presses, so the card reads `M` and Enter from key events, not from bindings.
- Merge carries the head commit and base branch on screen; when GitHub has another of either, nothing is merged.
- A key counts again only after its release: X11 sends a held key as new presses. Closing the panel forgets the first press.
- Chat resumes a conversation once, however many cards have it.
- Merge and Discard run beside the card write queue, one at a time per card.
- A refresh leaves a card that changed while GitHub was being asked, and drops a "why Merge is off" note once it no longer holds.
- Chat shows a running Session that has the card's conversation before it resumes one.
- `terminal_area.rs` and `terminal_area/cards.rs` are touched for the card's calls (GitHub, Session panes), which the panel does not own.

Left over: a lost KeyUp leaves M or Enter in `held` so the next press is ignored once (`cards_panel.rs` ~588); clear it where `armed` is cleared.
