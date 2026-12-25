# Retro records are kept in the Workspace

_2026-12-23. Decided while planning the retro the user asked for. Not built yet (Phases 61 and 62)._

A retro finds what repeats over weeks, but Claude Code deletes transcripts and Kiln's local data is not the source of truth ([ADR-0002](0002-markdown-tickets-with-derived-index.md)). So there is one small file per Session read, `.kiln/retro/<session id>.json`: difficulty, tokens by kind, counted patterns in their normal form, findings and what became of them.

- No prompts, no output, no paths outside the repository, no values that look like secrets.
- The counts over all Sessions are derived from these files and can be rebuilt.
- `format_version` stays 1: the folder is optional and older versions ignore it.
- A Session run outside Kiln has a record only when the user switched that on.

## Considered Options

- **Local app data only**: rejected, against ADR-0002, and a second PC would start from nothing.
- **In the usage record**: rejected; that one is rewritten while a Session runs, this one is written once.
