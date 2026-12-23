# The todo list is one markdown file in the Workspace

The user wants a quick list to add to and reorder by priority. It is kept as `todo.md` at the Workspace root: a markdown task list under `## High`, `## Normal`, `## Low` and `## Done`, where the order of the lines is the priority. Format and rules: [`FORMATS.md`](../FORMATS.md), "Todo list".

- **Separate from Tickets.** A todo has no ID, state machine, comments or Sessions, and works with Tickets off. An item can be turned into a Ticket by hand.
- **Markdown is the source of truth** (ADR-0002). The file is readable and editable in any editor; Kiln splices lines and keeps everything it does not understand. There is no index and no cache.
- **No IDs in the file.** An edit names an item by its text and checkbox and is applied to the file as it is at that moment, under the Workspace lock, with an atomic replace.

## Considered Options

- **A Ticket state or label for todos**: rejected; a one-line reminder should not cost a file, an ID and a sidebar that may be off.
- **An explicit priority or order key per item**: rejected; moving a line is the obvious way to reorder by hand, and a second source of order would disagree with it.
- **JSON in local app data**: rejected; user data belongs in the Workspace, where it is git-diffable and agents can read it.

## Consequences

- A new file may appear in the Workspace root; `kiln workspace init` does not create it. An existing `todo.md` is read as above and keeps its other lines.
- Items that share text are told apart by their order; if another program reorders such twins at the same moment, an edit may reach the other twin.
- The Workspace format version stays 1: nothing that exists changes.
