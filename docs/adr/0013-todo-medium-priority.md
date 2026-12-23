# The middle todo priority is Medium, and `## Normal` is still read

The user asked for High, Medium and Low (2026-12-23). The middle priority's heading in `todo.md` was `## Normal` ([ADR-0012](0012-todo-list.md)), so this changes a Workspace file format.

- **Write:** when Kiln has to add the middle heading (a new file, or one without it), it writes `## Medium`.
- **Read:** `## Medium` and `## Normal` (any case) are the same priority, for good.
- **Never rewritten:** an existing `## Normal` heading keeps its text. Items added or moved to Medium go under it. A file changes its heading only when the user edits it.
- **Both headings in one file:** both are read as Medium, in file order. New items go under the first one.
- **CLI:** `--medium` is the option and `"medium"` the JSON value of `priority`. `--normal` stays as a hidden alias. The JSON value changes for files with either heading, as it names the priority and not the heading.

## Considered Options

- **Rewrite `## Normal` on the next edit**: rejected; Kiln maps legacy values on read and never rewrites them (ADR-0002), and a one-item edit should be a one-line diff.
- **Rename only on screen and keep writing `## Normal`**: rejected; the file is meant to be read and edited by hand, so it should use the word the app uses.

## Consequences

- An older Kiln reads `## Medium` as a heading of the user's own: its items are kept but not listed, and adding an item makes a `## Normal` section. Nothing is lost, and this Kiln reads both.
- The Workspace format version stays 1.
