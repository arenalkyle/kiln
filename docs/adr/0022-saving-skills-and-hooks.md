# Kiln may save a Skill or a hook outside the Workspace, after the user saw all of it

_2026-12-23. Agreed with the user. Not built yet (Phase 54)._

[ADR-0009](0009-scripts-and-generated-skill.md) kept Kiln from writing into `~/.claude` or a repository. Improvements that agents and retros find are of little use there: Claude Code reads Skills and hooks from exactly those places.

- An approved proposal is saved for one project (`.claude/` in the repository) or for all (the first account's config folder). The user picks on the card.
- The card shows the full text, and saving checks that it is the text that was shown. A hook also says when it runs and that it runs by itself.
- Only the app saves, or the CLI on an interactive terminal. Agents cannot approve, and a paired phone cannot either.
- Kiln adds and never overwrites. A changed `settings.json` has a backup and can be undone.
- What Kiln itself brings to a Session is not saved there: it is passed at the start (Phase 56.1), so Claude outside Kiln does not change.

ADR-0009 stands for Scripts.

## Considered Options

- **Keep it in the Workspace and point to it from the Primer**: rejected; a hook does nothing there, and a Skill costs a line in every Session.
- **Let the agent write the files**: rejected; the text comes from logs and models, and a hook is a program.
