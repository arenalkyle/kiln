# kiln CLI

`kiln` works on a Workspace's Ticket files directly (through the same round-trip-safe code the app uses) and keeps the index current; the app does not need to be running.

## Global

- Workspace: `--workspace <path>`, else `KILN_WORKSPACE`, else the nearest folder above the current directory with `.kiln/`, else the Workspace path in Settings.
- `KILN_CONFIG_DIR` / `KILN_DATA_DIR` override the Settings and index locations (tests use these).
- Exit codes: `0` ok, `1` error (bad usage, invalid value, ambiguous ID, I/O), `2` Ticket not found.
- Errors go to stderr as `error: <message>`. With `--json`, successful output is a single JSON document on stdout.
- `<ID>` is a Ticket ID or a unique ID prefix, case-insensitive (`KILN-12`, `kiln-1`). An exact ID always wins over longer IDs sharing the prefix.
- State arguments: `not-started`, `in-progress`, `done` (case, spaces, `-` and `_` ignored). Priorities: `urgent`, `high`, `medium`, `low`.

## Commands

| Command | Effect |
| --- | --- |
| `create <title> [--parent ID] [--priority p] [--label l]... [--blocks ID]... [--discovered-from ID] [--body text] [--json]` | Creates a Ticket under the Workspace lock and prints its ID (`--json`: the Ticket, see below). `--blocks ID` means the new Ticket blocks `ID`. Referenced Tickets must exist. |
| `list [--state s] [--label l] [--all] [--json]` | Lists Tickets sorted by ID. Done Tickets older than `done_retention_days` are hidden unless `--all`. |
| `ready [--json]` | Not Started Tickets with no unfinished blocker. |
| `show <ID> [--json]` | One Ticket with relations, body and comments. |
| `update <ID> [--title t] [--state s] [--priority p] [--add-label l]... [--remove-label l]... [--add-blocks ID]... [--remove-blocks ID]... [--parent ID\|none] [--json]` | Changes only the named fields and bumps `updated`. Setting Done sets `closed`; leaving Done clears `closed` and `close_reason`. Prints the ID (`--json`: the Ticket). |
| `comment <ID> <text> [--author name] [--json]` | Appends a one-line comment; author defaults to `user`. |
| `close <ID> --reason <text> [--json]` | Sets Done, `closed` and `close_reason`. |

## JSON schema

Times are RFC 3339 UTC strings. Fields are never omitted; unset values are `null`.

`list` and `ready` print `{"tickets": [<summary>, ...]}`, sorted by ID.

`<summary>`:

```json
{
  "id": "kiln-12.1", "title": "Parse frontmatter",
  "state": "Not Started | In Progress | Done",
  "priority": "urgent | high | medium | low | null",
  "labels": ["core"], "parent": "kiln-12 | null",
  "created": "2026-12-21T10:00:00Z", "updated": "2026-12-21T10:00:00Z",
  "closed": "2026-12-22T09:00:00Z | null",
  "path": "/abs/path/to/tickets/kiln-12.1.md"
}
```

`show` (and every write command with `--json`) prints `<summary>` plus:

```json
{
  "blocks": ["kiln-13"], "blocked_by": ["kiln-9"], "children": ["kiln-12.1.1"],
  "discovered_from": ["kiln-8"], "close_reason": "string | null",
  "ready": true, "body": "markdown text, including the ## Comments section",
  "comments": [{"at": "2026-12-21T11:00:00Z", "author": "user", "text": "..."}]
}
```

`blocked_by` lists every Ticket that blocks this one (any state, legacy `blockedBy` included); `ready` is true when the Ticket is Ready.
