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

## Duplicate IDs

After a git sync two files can claim the same Ticket ID (the `id` key, or the file name for legacy files). `Index::sync` and `Index::rebuild` detect this and call `ticket::renumber_duplicates`, which holds `.kiln/lock` and applies these rules:

- The Ticket with the earliest `created` keeps the ID. A tie goes to the lexicographically smaller file name. Every other Ticket in the group is renumbered.
- A renumbered top-level Ticket gets the next ID from `.kiln/counter` (IDs already used by any file are skipped). A renumbered child gets the next free child number under its parent.
- The file moves to `tickets/<new id>.md`, its `id` key is updated, `updated` is bumped and a comment `kiln: renumbered from <old> to <new>: duplicate ID after sync` is appended. Every other byte of the file is kept (round-trip rules above).
- Children: when the parent ID is itself a duplicate group, the renumbered child of that group (a Ticket that also lost its own duplicate-ID tie) follows the renumbered parent: it gets an ID under the parent's new ID and its `parent` key is rewritten to it. This applies recursively (grandchildren). Children whose own IDs are not duplicated cannot be told apart by side, so they stay with the Ticket that kept the ID.
- References are not rewritten. A `blocks`, `parent`, `discovered_from` or `blockedBy` entry in any other Ticket that names a duplicated ID is ambiguous, so it keeps pointing at the Ticket that kept the ID. Those other files are never touched.
- Files that fail to parse are ignored by renumbering. A second sync finds no duplicates and changes nothing.

## Index

The SQLite index lives at `<local app data>/index/<hash>.sqlite` (`KILN_DATA_DIR` overrides the data folder; `<hash>` is a 64-bit FNV-1a hash of the canonical Workspace path, one file per Workspace). It is derived data: deleting it loses nothing.

- Schema version 2. Tables: `meta` (`schema_version`), `sessions` and `session_files` (see Sessions below), `tickets` (one row per file: ID, title, state, priority, parent, created/updated/closed as Unix seconds, file mtime and size), `labels`, and `edges` (`from_id`, `to_id`, `kind` = `blocks` | `parent` | `discovered_from`). `A.blocks: [B]` is the edge `A -> B` (`blocks`); legacy `blockedBy: [X]` on Y is `X -> Y` (`blocks`); `parent` is `child -> parent`; `discovered_from` is `ticket -> source`.
- Schema version mismatch, a failed integrity check, or a file that is not a database: the file is deleted and recreated, and the next `sync` re-reads every Ticket file.
- `sync` re-reads files whose size or modification time changed (and any file modified in the last 2 seconds), and drops rows of removed files. Files that do not parse are reported and left out.
- Done Tickets older than Settings `done_retention_days` (by `closed`, else `updated`) are hidden by `list` unless asked for; they are never deleted.
- `IndexService` watches `tickets/` (debounced 200 ms) and runs `sync` after changes.

## Event log

Local app data, never part of a Workspace. One spool file per Session: `<local app data>/events/<session id>.jsonl` (`KILN_DATA_DIR` overrides the data folder). Session IDs are 20 lowercase hex digits (12 of Unix milliseconds, 8 random), so they sort by start time; the hook accepts only ASCII letters, digits, `-` and `_`. One JSON object per line, UTF-8, `\n`-terminated, append-only. Readers skip and count lines that are not valid events, leave an unfinished last line for the next read, and resume by byte offset. A line with another `v` is skipped.

Hook line, written by `kiln-hook` (one `write` of one whole line):

```json
{"v":1,"ts":"2026-12-21T10:00:00.250Z","session":"01a297f1437c943970f2","payload":{"session_id":"abc","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"}}}
```

- `ts`: RFC 3339 UTC with milliseconds. `session`: the `KILN_SESSION` ID.
- `payload`: the Claude Code hook JSON, verbatim apart from whitespace outside strings (so the line stays one line). If stdin is not a JSON object (it must start with `{`, end with `}`, balance brackets and close its strings) it is stored as a JSON string. A payload of 4 MiB or more is replaced by `{"kiln_truncated":true,"bytes":N}`. Empty stdin writes nothing.
- Without `KILN_SESSION` or `KILN_DATA_DIR`, or with an unsafe session ID, the hook does nothing. Failures to write are swallowed (best effort: one line in `<data>/hook-errors.log`).
- Event type comes from `hook_event_name`: `SessionStart`, `UserPromptSubmit` (`prompt`), `PreToolUse` (`tool_name`, `tool_input`), `PostToolUse` (also `tool_response`, summarised to 200 characters), `Notification` (`message`), `Stop`, `SubagentStop`, `SessionEnd` (`reason`); anything else is an unknown event, kept raw. An event is tagged sub-agent when the type is `SubagentStop` or the payload has a non-null `agent_id`, `subagent_id` or `parent_tool_use_id`, or `is_sidechain: true`.

Kiln line, written by Kiln itself, same envelope with `kiln` instead of `payload`:

```json
{"v":1,"ts":"2026-12-21T10:00:00.000Z","session":"01a297f1437c943970f2","kiln":{"type":"session_started","binding":{"kind":"scratch"},"workspace":"/canonical/workspace","cwd":"/work/repo","agent":"claude","branch":"ux-12-fix"}}
```

- `session_started`: written before the terminal is spawned. `binding` is `{"kind":"ticket","id":"kiln-12"}`, `{"kind":"external","id":"UX-12","url":"..."}` or `{"kind":"scratch"}`. `workspace` is the canonical Workspace root the Session belongs to; `branch` is `git rev-parse --abbrev-ref HEAD` of `cwd` at start, or `null`.
- `terminal_attached`: `{"type":"terminal_attached","terminal":3}` (the terminal's number in that Kiln process).
- `terminal_exited`: `{"type":"terminal_exited","code":0}` (`code` may be `null`).
- `start_failed`: `{"type":"start_failed","error":"..."}`.

### Agent settings file

When Kiln starts a Session whose agent command is `claude` (program name `claude`, any extension), it adds `--settings <local app data>/agent/claude-settings.json` and does not touch the user's own Claude settings. The file registers `kiln-hook` (absolute path of the binary next to the running Kiln executable, quoted, forward slashes) for `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Notification`, `Stop`, `SubagentStop` and `SessionEnd`; the two tool events carry `"matcher": "*"`:

```json
{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"\"/path/to/kiln-hook\""}]}],"Stop":[{"hooks":[{"type":"command","command":"\"/path/to/kiln-hook\""}]}]}}
```

It is rewritten (atomically) only when its content changes. Other agent commands get no extra arguments. The agent's terminal gets `KILN_SESSION` (Session ID), `KILN_DATA_DIR` and `KILN_CONFIG_DIR` (resolved), `KILN_WORKSPACE` (Workspace root) and, for a Ticket Session, `KILN_TICKET`.

### Sessions

A Session is one agent run in one terminal, bound to exactly one of a Ticket, an External ticket or Scratch. States:

| State | Entered when |
| --- | --- |
| `starting` | `session_started` is logged. |
| `running` | the first hook event arrives. |
| `ended` | the main agent's `SessionEnd` event, `start_failed`, or `terminal_exited`, whichever comes first (an exit code arriving later is still recorded). |

Binding: a Session started on a Ticket keeps it. A Scratch Session binds to an External ticket at its first main-agent `UserPromptSubmit`: the first match of `\b(PREFIX)-\d+\b` (case-insensitive, prefixes from Settings `external_prefixes`) in the prompt, else in the `branch` recorded at start. The ID is written with the prefix as spelled in Settings and the URL is the template with `{id}` replaced. Later prompts never rebind; `UXX-1`, `aUX-1` and `UX-12abc` do not match. Sub-agent events never bind.

Index tables (derived, rebuilt from the logs): `sessions` (one row per Session of any Workspace, with its `workspace` key and the counters shown by `kiln session show`) and `session_files` (per log: byte offset read so far, and whether the log belongs to another Workspace). `sync_sessions` reads only the bytes after the stored offset, and drops rows whose log is gone. Detection depends on the Settings prefixes at the time a prompt is read; rebuilding applies the current ones.

## Layout files

Saved terminal layouts are local app data, not part of a Workspace: `<local app data>/layouts/<name>.json` (`KILN_DATA_DIR` overrides the data folder). A layout is the pane tree plus how to start each tab, never live state: loading one spawns fresh shells. The layout named `last` is rewritten after every change and restored on start; it is not listed among the saved names.

Names are 1 to 64 characters from ASCII letters, digits, space, `-`, `_` and `.`, not starting with `.`, with no surrounding spaces. Files are written to a temp file and renamed.

```json
{
  "version": 2,
  "focus": 1,
  "windows": [
    {
      "focus": 0,
      "bounds": { "x": 1920.0, "y": 80.0, "w": 800.0, "h": 520.0 },
      "root": { "type": "pane", "active": 0, "tabs": [{ "title": "pwsh" }] }
    }
  ],
  "root": {
    "type": "split",
    "axis": "row",
    "ratio": 0.5,
    "first": { "type": "pane", "active": 0, "tabs": [{ "title": "pwsh", "cwd": "C:\work" }] },
    "second": {
      "type": "pane",
      "active": 1,
      "tabs": [
        { "title": "sh", "program": "sh", "args": ["-l"], "cwd": "/work" },
        { "title": "pwsh" }
      ]
    }
  }
}
```

- `version`: format version, currently `2`. Version `1` files (4.1, no detached windows) are still read and are written back as version `2` on the next save; any other version is rejected, not rewritten.
- `root` and `focus` describe the main window. `windows` (version 2, omitted when empty) lists the detached windows in creation order, each with its own pane tree (`root`, same node format) and `focus` (focused pane index in that tree's reading order), plus optional `bounds` (`x`, `y`, `w`, `h` in logical pixels, global screen coordinates). A saved layout never names live terminals: loading spawns every tab of every window fresh, main window first. On load, `bounds` is used only if its top-left corner is on a connected display and the size is at least 200 by 120; otherwise the window opens centered. Detached windows left with no tab (every spawn failed) are dropped.
- `focus`: index of the focused pane in the main window in reading order (depth first, `first` before `second`).
- Node `type: "split"`: `axis` is `row` (children side by side, `first` on the left) or `column` (stacked, `first` on top); `ratio` is the share given to `first`, clamped to 0.1 to 0.9 on read.
- Node `type: "pane"`: `tabs` in tab order and `active`, the active tab index (clamped on read).
- Tab: `title` (label until the shell sets its own), optional `program` (the system shell when absent: pwsh, powershell, then cmd on Windows; the login `$SHELL` elsewhere), optional `args` and `cwd` (the Workspace root, then the home folder, when absent or no longer a folder).
- Panes that end up with no tab after loading (every spawn failed) are dropped and their sibling takes the space.
