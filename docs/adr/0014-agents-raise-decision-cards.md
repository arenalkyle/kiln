# Agents raise Decision cards with typed fields

Until now only Kiln's own code raised cards. The user wants an agent to be able to ask, on a card as clear as [Infinitary's](https://docs.getinfinitary.com/cards-and-decisions). `kiln decide` raises one.

- **Typed fields, not markup.** Question, one-sentence answer, 2 or 3 options (label, what it gives up, what it gets, what a click does), exactly one recommended, optional evidence. The app decides the layout. Agent text is shown as plain text, never as HTML or Markdown.
- **Limits are enforced by the command**, which refuses with the rule and the measured length, so the agent rewrites. Nothing is cut silently.
- **It does not wait.** The command prints the card's ID and returns. The answer reaches the Session later through the delivery queue, under the safety rules accepted review findings already have. A blocked command would hold a tool call open, and Kiln never writes to a Session during one.
- **Always open to the user:** something else (text), later, and decline, besides the options.
- **One question, one place.** The Primer tells the agent to use its own question prompt when it cannot go on without the answer, `kiln decide` when it can, and never both for one question.
- **Storage** is the card log and delivery log in local app data, extended with optional keys and new record types. No Workspace file changes.

## Considered Options

- **Agent-written HTML or Markdown cards**: rejected; the wording and layout rules could not be enforced, and agent markup in the app is a risk.
- **A blocking command that prints the answer**: rejected for the reason above, and agents limit how long a command may run.
- **Intercepting the agent's own question prompt**: rejected; it depends on one agent's internals, and that prompt already works in the terminal.

## Consequences

- An answer arrives only when the Session is idle and its terminal is open. A card of an ended Session can still be answered; the delivery stays pending and says why.
- An older Kiln ignores the new keys and skips the new record types, so there a card put aside looks open.
