# Script files and the generated skill

An approved Script is one markdown file, `scripts/<name>.md`, in the Workspace: frontmatter (`description`, `machine`, `os`, `kind`, `key`, `created`) and each step in full in a fenced block. `<name>` comes from the program and subcommand (or, for a lookup, the file it ended at), in `a-z`, `0-9` and `-` only; an existing file is never overwritten (`<name>-2.md`, ...). Agents find Scripts through a generated skill, `.claude/skills/kiln-scripts/SKILL.md` in the Workspace, listing name, description and machine, and through the Primer, which names the skill's path. Both formats are in `docs/FORMATS.md`.

The commands come from agent event logs, so they are untrusted and may hold secrets. Nothing is saved until the user has seen the whole text and approved it. The Decision card stores references into the log and a SHA-256 of the text, not the text; showing and saving both read the log and refuse text that does not match. Candidates that look secret, hold control or invisible characters, or exceed 8 KiB get no card. Command text never goes into a file name, a description, the skill or the Primer. The CLI saves only after confirmation on an interactive terminal, so an agent cannot approve its own command through `kiln`.

## Considered Options

- **Keep the command text in the card**: rejected; it would copy possible secrets into a second file before the user has decided.
- **Install the skill in `~/.claude` or in each repository**: rejected; Kiln would be writing outside the Workspace, into places the user and their team own. The skill is discovered natively in Sessions started in the Workspace; elsewhere the Primer points to it.
- **Runnable script files (`.sh`, `.ps1`)**: rejected; a lookup is not a shell script, commands differ between machines, and markdown is read, not executed.

## Consequences

- Kiln rewrites `SKILL.md` only while it ends with the hash line of what Kiln last wrote; an edited file is left alone for good.
- Dismissed and saved candidates are remembered in the local card store, so another machine can be asked about the same command; a Script whose `key` is already in the Workspace is not offered again.
