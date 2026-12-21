# File formats (version 1)

## settings.toml

Location: OS config dir, `<config_dir>/settings.toml` (`directories::ProjectDirs::from("", "", "Kiln")`; e.g. `%APPDATA%\Kiln\config` on Windows). Override the directory with `KILN_CONFIG_DIR`. Local app data (index, event log, later) uses the OS local data dir; override with `KILN_DATA_DIR`. A missing file means all defaults. Unknown keys are preserved on save. Writes are atomic (temp file + rename).

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `workspace_path` | string path, optional | absent | The Workspace folder. |
| `id_prefix` | string | `"kiln"` | Prefix for new Ticket IDs. ASCII letters and digits, starting with a letter; case preserved. |
| `agent_command` | string | `"claude"` | Command run in a Session's terminal. |
| `reviewer_cli` | `"codex"`, `"copilot"` or `"none"` | `"none"` | |
| `done_retention_days` | integer | `30` | Done Tickets stay visible this long, then are hidden, never deleted. |
| `external_prefixes` | array of tables | `[]` | Each: `prefix` (string, e.g. `"UX"`), `url_template` (string, `{id}` is replaced by the full ID). |

## Workspace layout

Any markdown folder can be a Workspace; `kiln workspace init` adds, without touching existing files:

```
tickets/        Ticket files (tickets/<id>.md)
external/       External ticket stubs
scripts/
conventions/
brain/
.kiln/
  config.toml   Workspace config (below)
  counter       Next Ticket number, plain decimal text (starts at 1; written by ticket creation)
  lock          Exclusive advisory lock file (empty); held while writing shared state
```

`open` fails with a clear error when `.kiln/config.toml` is missing.

## .kiln/config.toml

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `prefix` | string | given to `init` (default from Settings `id_prefix`) | Same rule as `id_prefix`. |
| `format_version` | integer | `1` | Versions other than 1 are refused. |

Unknown keys are preserved by the loader.

## Ticket file

Path: `<workspace>/tickets/<id>.md`. Encoding UTF-8 (an optional leading BOM is kept). YAML frontmatter between `---` lines, then the markdown body, then an optional `## Comments` section.

### Frontmatter keys

| Key | Type | Written | Notes |
| --- | --- | --- | --- |
| `id` | Ticket ID string | always | `<prefix>-<n>`, children `<parent>.<n>`. See Ticket IDs. |
| `title` | string | always | Single line. |
| `state` | `Not Started` \| `In Progress` \| `Done` | always (new files) | Exact spelling. |
| `priority` | `urgent` \| `high` \| `medium` \| `low` | optional | Omitted when unset. |
| `labels` | list of strings | always (new files) | `[]` when empty. |
| `blocks` | list of Ticket IDs | always (new files) | `A.blocks: [B]` means A blocks B. |
| `parent` | Ticket ID or `null` | always (new files) | Parent is not a blocker. |
| `discovered_from` | list of Ticket IDs | always (new files) | Side-work found while on these Tickets. Not a blocker. |
| `created` | RFC 3339 timestamp, UTC | always | e.g. `2026-12-21T10:00:00Z`. |
| `updated` | RFC 3339 timestamp, UTC | always | Set by the caller; the file layer never bumps it. |
| `closed` | RFC 3339 timestamp, UTC | optional | Omitted when unset. |
| `close_reason` | string | optional | Written by `close --reason`. |

Unknown keys are preserved. Lists may use flow style (`[a, b]`) or block style (`- a`). Other YAML features (comments, quoting) are read normally.

### Example

```markdown
---
id: kiln-12.1
title: Parse frontmatter
state: In Progress
priority: high
labels: [core, tickets]
blocks: [kiln-12.2]
parent: kiln-12
discovered_from: []
created: 2026-12-21T10:00:00Z
updated: 2026-12-21T11:30:00Z
---
Body text, any markdown. A line `---` here is body text.

## Comments
- 2026-12-21T11:00:00Z kyle: started on the parser
```

### Dependencies

- `blocks` is the only key that holds a Ticket back: a Ticket is blocked while any Ticket that lists it in `blocks` is not Done.
- `parent` and `discovered_from` never block. Child Tickets are independent unless linked by `blocks`.
- A blocker ID that does not exist in the Workspace holds nothing back.
- Ready: state Not Started and no unfinished blocker (see above).
- Legacy `blockedBy: [X]` on Ticket Y means X blocks Y. It is read as an incoming edge, so Ready honours it. It is never written.

### Ticket IDs

- Format `<prefix>-<n>` with `n >= 1` (`kiln-12`), children `<parent>.<n>` (`kiln-12.1`, `kiln-12.1.3`). Prefix: ASCII letters and digits, starting with a letter.
- Case is preserved when printing. The prefix compares case-insensitively; numbers compare numerically.
- Leading zeros and empty segments are invalid.
- New Tickets are created with `create_ticket`, which holds `.kiln/lock` for the whole step: it allocates the ID, then writes `tickets/<id>.md` atomically. It fails if that file already exists, so IDs cannot collide.
- Top-level IDs come from `.kiln/counter`, advanced under the lock.
- Child IDs are the largest existing direct child in `tickets/` plus one (or `1`), scanned under the lock.

### Comments

Under a line `## Comments`, each comment is one line:

```
- <RFC 3339 UTC> <author>: <text>
```

- `author` has no `:` and no line breaks. `text` is one line.
- Only the first `## Comments` heading starts the section. It ends at the next `## ` heading or EOF. Lines that do not match the pattern are kept as body text.
- New comments go after the last existing comment. A missing section is created at the end of the body, after a blank line.

### Legacy kyle-hub tickets

Read-only mapping. Files are never rewritten just to convert them.

- `id` absent: use the file name without `.md` if it is a valid Ticket ID. The ID is kept in memory only; no `id` key is written unless the caller changes it. Otherwise it is an error.

- `state` absent: use `status` (case-insensitive, trimmed):
  - `done`, `completed`, `complete`, `closed`, `canceled`, `cancelled` → Done
  - `in progress`, `started`, `in review`, `review`, `doing`, `active` → In Progress
  - anything else, including `backlog`, `todo`, `triage`, `unstarted` or empty → Not Started
- `state` present: it wins over `status`. Any other value is an error.
- `labels` absent: use `tags`.
- `blockedBy`: see Dependencies.

Writing a legacy file changes only fields the caller modified. A modified `state` or `labels` is appended as a new key. `status`, `tags` and `blockedBy` are left as they are.

### Round-trip rules

- `render(parse(text)) == text` byte-for-byte for any unmodified Ticket. This holds for unknown keys, key order, YAML comments, quoting, CRLF or LF, a missing final newline, and any body.
- Changing a field replaces only that key's lines, keeping the file's line ending. Clearing an optional key removes only that key. New keys are appended at the end of the frontmatter.
- A value is written plain when it is safe, otherwise single-quoted. Titles with line breaks are an error.
- Comments are added by inserting one line. No other body text changes.
- Writes are atomic (temp file and rename).
