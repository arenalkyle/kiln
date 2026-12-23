# Token usage per Session is recorded in the Workspace

_2026-12-23. Decided by the planning agent; the user asked for usage per Ticket ([next-round.md](../next-round.md), P2.1) and delegated the open questions. Not built yet._

A Ticket's token total is the sum of its Sessions. The counts come from Claude Code's transcripts, which Claude Code deletes after a while, and Kiln's own `usage.json` keeps 7 days. A total that lasts needs a record, and [ADR-0002](0002-markdown-tickets-with-derived-index.md) does not allow one that lives only in the index or in local app data.

So the Workspace gets one small file per Claude Session, `.kiln/usage/<session id>.json`:

```json
{
  "v": 1,
  "session": "01a297f1437c943970f2",
  "ticket": "kiln-12",
  "updated": "2026-12-23T10:00:00Z",
  "models": { "claude-opus-5-6": { "input": 1200, "output": 5400, "cache_write": 80000, "cache_read": 910000 } }
}
```

- Token counts only: no prompts, paths, cost or share of a limit.
- `ticket` is the Session's binding when the file was written, and is left out for a Scratch Session. Where the event log is at hand, its binding wins.
- Only the Kiln that runs the Session writes its file, atomically. One file per Session means that two computers sharing a Workspace never write the same one.
- A record is never replaced by smaller counts, as the transcript it came from may be gone.
- Unknown keys are kept. A file that does not parse, or has another `v`, is left alone and counts as "not recorded".
- `format_version` stays 1: the folder is optional and older versions ignore it.

## Considered Options

- **In the Ticket's frontmatter**: rejected; every running Session would keep rewriting a file the user edits, and two Sessions of one Ticket would write over each other.
- **One file for all Sessions**: rejected; it needs a lock and conflicts when a Workspace is synced.
- **Longer samples in `usage.json`**: rejected; local app data only, against ADR-0002, and it would grow by every message.
- **Counting again from the transcripts each time**: rejected; they are deleted after `cleanupPeriodDays`.

## Consequences

- The records travel with the Workspace. One kept in git shows them as changed files unless its owner ignores `.kiln/usage/`; Kiln does not edit a `.gitignore`.
- Sessions whose transcripts were gone before this was built have no record. Kiln says so and does not show zero.
