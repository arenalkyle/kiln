# File formats (version 1)

## settings.toml

Location: OS config dir, `<config_dir>/settings.toml` (`directories::ProjectDirs::from("", "", "Kiln")`; e.g. `%APPDATA%\Kiln\config` on Windows). Override the directory with `KILN_CONFIG_DIR`. Local app data (index, event log, later) uses the OS local data dir; override with `KILN_DATA_DIR`. A missing file means all defaults. Unknown keys are preserved on save. Writes are atomic (temp file + rename).

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `workspace_path` | string path, optional | absent | The Workspace folder. |
| `tickets_enabled` | boolean | `false` | Shows the Ticket UI (sidebar, Ticket chips and cards, Working Doc). Absent, as in files written before it existed, means off, even in a Workspace that has Tickets. Ticket files, the CLI and the hook are not affected. |
| `id_prefix` | string | `"kiln"` | Prefix for new Ticket IDs. ASCII letters and digits, starting with a letter; case preserved. |
| `agent_command` | string | `"claude"` | Command run in a Session's terminal. |
| `playwright_mcp_command` | string | `""` | Command of the Playwright MCP server, e.g. `"npx @playwright/mcp@latest"`. When set, a Claude Session gets its own browser (see "Session browser"); empty means off. |
| `editor_command` | string, optional | absent | Command for "Open in external editor", e.g. `"code -w"`. `{path}` is replaced by the file, else the path is appended. Blank means the system default application. |
| `reviewer_cli` | `"codex"`, `"copilot"` or `"none"` | `"none"` | Which reviewer CLI "Review" runs. |
| `reviewer_command` | string, optional | absent | Overrides the reviewer's built-in command; blank means the default. See "Reviewer commands". |
| `review_timeout_secs` | integer | `600` | A review running longer is killed and recorded as `timeout`. |
| `done_retention_days` | integer | `30` | Done Tickets stay visible this long, then are hidden, never deleted. |
| `external_prefixes` | array of tables | `[]` | Each: `prefix` (string, e.g. `"UX"`), `url_template` (string, `{id}` is replaced by the full ID). |
| `terminal_font_size` | integer | `14` | Text size of every terminal in points, 9 to 28. A number outside the range is clamped (a fraction is rounded) on load; any other value means the default. Older builds keep the key on save. |
| `notifications` | boolean | `true` | Desktop notifications when a Claude Session needs the user (permission, question, bell, error, new Decision card) while its terminal is not the focused pane of an active Kiln window. |
| `notify_when_finished` | boolean | `true` | Also when it finishes a turn. No effect while `notifications` is `false`. |
| `claude_scrollback` | boolean | `true` | Terminals Kiln opens get `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1` (Claude Code's classic renderer, so Kiln has the scrollback; each run's scrollback holds only that run), unless that variable or `CLAUDE_CODE_NO_FLICKER` is already set. |
| `claude_folding` | boolean | `false` | "Full output with folding" (ADR-0034). A Session started while on, with Claude Code in its normal mode (`claude_scrollback` on, or `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN` set; never with `CLAUDE_CODE_NO_FLICKER`), gets `"verbose": true` in a `--settings` file of its own name (`claude-settings-full*.json`) and its long output is drawn folded. Which parts are open and how tall a box was dragged are kept in memory with the terminal, not saved. |
| `idle_alert_minutes` | integer | `50` | A Claude Session with no message for this long is marked in the Session bar (not after `/clear` until a prompt), with a desktop notification (while `notifications` is on) and a sound. `0` turns it off. |
| `keep_awake` | boolean | `true` | Keeps the computer awake, the screen free to turn off, while a Claude works, and 30 s longer. |
| `sounds` | boolean | `true` | Kiln's own sounds. The three keys below count only while it is on. A desktop notification for an event Kiln plays a sound for is silent. |
| `sound_permission` | boolean | `true` | When Claude needs permission or an answer, also while its terminal is in front. Once per prompt. |
| `sound_idle` | boolean | `true` | With the idle alert. |
| `sound_finished` | boolean | `false` | When Claude finishes a turn. |
| `muted` | boolean | `false` | No sound and no desktop notification, whatever the keys above say. Set by the bell in the title bar. |
| `no_comment_repos` | array of strings | `[]` (absent) | Absolute folders of main checkouts where Claude writes no code comments; linked worktrees are covered. Up to 10 (more is a validation error); absolute paths only. Folders that are gone are left out of the Primer. Written only when non-empty. Files without the key read as empty. |

### Keys added for Phases 45 to 64

All optional. A key at its default is not written; this includes `merge`, `method` and `one_pr` of a `[[repos]]` entry (`path` is always written). A value Kiln cannot use (unknown word, wrong type, out of range) never stops the file from loading: the key reads as its default, settings validation reports it by name, and saving writes the value back for as long as the setting stays at its default. In a list (`[[accounts]]`, `[[repos]]`, `pinned_folders`, `status_bar_hidden`, `notify_off`), an entry that cannot be read is left out on its own, so a `[[repos]]` entry left out is never merged; saving writes it back at its old place. An unknown `merge` or `method` keeps its entry and reads as the default. Unknown keys inside these tables are preserved. Older builds keep all of them as unknown keys.

| Key | Type | Default | Range and notes |
| --- | --- | --- | --- |
| `theme` | `"system"`, `"light"`, `"dark"` | `"system"` | Colours of the window. |
| `shell` | string | `""` | Command of the shell in new terminals; blank means the system's. A path to a file may hold spaces; else the first word is the program and double quotes group. |
| `status_bar_hidden` | array of strings | `[]` | Status bar items switched off: `five_hour`, `seven_day`, `spend`, `cost_today`, `tokens`, `model`, `context`, `cache`, `lines`, `checks`, `activity`, `running`. Other names are kept and do nothing. |
| `[shortcuts]` | action name = keys (string) | empty | Only the keys the user changed, as `ctrl-alt-shift-cmd-key` (`cmd` is the Windows or Super key). Names: `new_shell`, `close_tab`, `close_pane`, `split_right`, `split_down`, `maximise_pane`, `paste`, `find`, `detach_tab`, `redock_tab`, `focus_left`, `focus_right`, `focus_up`, `focus_down`, `next_tab`, `previous_tab`, `focus_session_bar`, `toggle_ticket_sidebar`, `new_ticket`, `filter_tickets`, `toggle_diff_sidebar`, `search_sessions`. A saved key wins over a default. Unknown names are kept; a value that cannot be used counts as not set. |
| `[hidden_warnings]` `patterns` | array of strings | `[]` | Commands that raise no warning, such as `"git checkout *"`. A pattern is matched against the words of one part of a command (a chain is split at `&&`, `||`, `|`, `;`, `&` and newlines; wrappers such as `sudo` are left out): `*` stands for zero or more words, double quotes hold a word with spaces, `\"` is a quote itself, a word `\*` is a star itself (`rm -rf \*` leaves `rm -rf /` warning) and any other backslash is as written (before a quote, two are one), `␊`, `␍` and `␉` stand for a line feed, a carriage return and a tab, which a one-line field drops, the program is compared by its bare name, and git's options before the subcommand may be left out. One whose first word is missing, is `*` or `\*`, or starts with `-` names no program and matches nothing. Some commands are hidden only by a pattern that is their whole command as run, a lone `*` written `\*`; no other pattern, `rm -rf *` or `ls *` included, hides them: a deletion of files or a database with a pipe anywhere before it in the command (`| Remove-Item`, `| while read f`), a git command fed by a pipe, one run by `xargs`, and a deletion of files with any word that is not simple, or cut by a bracket or block, with a `.` or `..` path or a bare drive (`rm -rf .`, `../x`, `Remove-Item -Recurse C:`), or by a `find` that names no folder to look in. A word is simple when it is plain literal text, quoted only around text with no shell-special character (`~ * ? [ ] { } ( ) < > | & ; , ! # @ % ^ $` and the backtick, plus `\` outside PowerShell) with every quote closed, or an absolute or `~/` path with an unquoted wildcard and no quote, escape or space. So a deletion of a variable or of a relative wildcard (`rm -rf $f`, `rm -rf ./*`, `rm -rf *`, `find . -delete`) is offered and matched only as the exact whole command, and a typed `rm *` hides only deletions of simple words. A git command after an earlier pipe that does not feed it is matched as usual. A file deletion's words are matched only by a pattern that is itself a plain deletion: with any lone `*` (the typed wildcard) left out, every quote closed and no empty pair (`""` or `''`; an apostrophe pair between double quotes is text) touching another character, and then, with `'` and `\"` read as text, a shell (POSIX or PowerShell) reads it as one command whose words are all simple and name no `.` or `..` path or bare drive, and whose `find` names a folder unless a typed `*` is there. Any other pattern, such as `rm -rf ""*` or `rm -rf ""~`, hides only the command that is its whole text. This is decided when matching, so it covers patterns already saved. |
| `[hidden_warnings]` `same_file` | boolean | `false` | Hides the warning that two Sessions edit one file, for all files. |
| `[panel_sides]` `sessions`, `tickets` | `"left"` or `"right"` | `"left"` | Side of the Session bar and the Tickets panel. |
| `[panel_sides]` `diff`, `todo`, `ghosts`, `plan` | `"left"` or `"right"` | `"right"` | Side of each panel. |
| `[[accounts]]` `id`, `name`, `colour`, `dir` | strings; `dir` a path | `[]` | Claude accounts besides the one of `~/.claude` (ADR-0019). `id` is required; a missing `dir` means Kiln's own folder for the `id`. |
| `pinned_folders` | array of paths | `[]` | Folders pinned in the start box. |
| `[folder_accounts]` | folder path = account `id` | empty | The account last used in a folder. |
| `trim_output` | boolean | `true` | Shorten long command output before Claude reads it. |
| `trim_output_chars` | integer | `8000` | 1000 to 1000000. |
| `fresh_suggest_tokens` | integer | `200000` | 10000 to 10000000. Context size from which Kiln suggests a fresh Session. |
| `[fresh_suggest_models]` | model name = integer | empty | The same limit for one model, same range. A model name without a suffix also covers its `[1m]` and dated forms; an exact name wins. |
| `[models]` `search`, `run`, `build`, `review`, `hard`, `retro` | string, not blank | `"haiku"`, `"haiku"`, `"sonnet"`, `"haiku"`, `"opus"`, `"haiku"` | Claude model for each job. `hard` is not used yet. |
| `[ghosts]` `on` | boolean | `false` | |
| `[ghosts]` `max_running` | integer | `2` | 1 to 8. |
| `[ghosts]` `stop_at_percent` | integer | `80` | 1 to 100, of the account's 5-hour limit. |
| `[[repos]]` `name`, `path` | string, path | `[]` | A repository on this PC; a blank `name` means the folder's name (ADR-0020). |
| `[[repos]]` `merge` | `"stop"` or `"when_green"` | `"stop"` | Whether Kiln may merge a Ghost's pull request. |
| `[[repos]]` `method` | `"merge"` or `"squash"` | `"merge"` | |
| `[[repos]]` `one_pr` | boolean | `false` | One pull request for all sub-Tickets. |
| `[[repos]]` `checks` | array of strings | `[]` | Commands a Ghost's work has to pass, run in its worktree one after another. Words are split at spaces, double quotes group; there is no shell. Without any, Testing passes. |
| `[[repos]]` `mcp_servers` | array of strings | `[]` | MCP servers a Ghost may use there. |
| `[retro]` `on`, `outside` | boolean | `false` | `outside` also reads Claude sessions run outside Kiln. |
| `[retro]` `times`, `sessions` | integer | `3`, `2` | 1 to 1000. |
| `[retro]` `days` | integer | `30` | 1 to 3650. |
| `[retro]` `min_tokens` | integer | `200000` | 0 or more. Smaller Sessions are not read. |
| `[phone]` `on` | boolean | `false` | |
| `[phone]` `port` | integer | `0` | 0 to 65535; 0 until Kiln picks one, then kept. |
| `[phone]` `keep_awake` | boolean | `true` | Stay awake while something waits for an answer. |
| `[phone]` `notify_off` | array of strings | `[]` | Kinds of phone notification switched off. |
| `[phone]` `ntfy` | string | `""` | ntfy address for notifications; blank means none. |
| `[top_bar]` `order`, `hidden` | arrays of strings | `[]`, `[]` | The top bar's button order and the buttons hidden. Names Kiln does not know are kept and ignored. |
| `first_account_name` | string | `""` | The nickname of your own login; blank, or its email, means none. A `name` of `[[accounts]]` follows the same rule. |
| `first_account_colour` | string | `""` | The colour name of your own login; blank means none. Older versions keep it as an unknown key. |
| `first_account_removed` | boolean | `false` | Your own login is taken off Kiln's list: new work uses the first of `[[accounts]]`. Its folder is never deleted. Older versions keep it as an unknown key and list the account again. |
| `status_bar_text` | integer | `12` | Status bar text size in px, 11 to 18. A number outside the range is clamped on load; a value that is not a whole number reads as the default and is kept as written. |
| `result_cards` | boolean | `true` | Cards are raised when work is done. |
| `tree_pages` | boolean | `false` | Saves a page when a Ghost tree is done. |

On macOS and Linux the chimes are copied to `<local app data>/sounds/*.wav` for the program that plays them (a cache; safe to delete).

## Workspace layout

Any markdown folder can be a Workspace; `kiln workspace init` adds, without touching existing files:

```
tickets/        Ticket files (tickets/<id>.md)
external/       External ticket stubs
scripts/
conventions/
brain/
todo.md         Your todo list (Todo list, below); made on the first add
.kiln/
  config.toml   Workspace config (below)
  counter       Next Ticket number, plain decimal text (starts at 1; written by ticket creation)
  lock          Exclusive advisory lock file (empty); held while writing shared state
  usage/        One usage record per Claude Session (Usage record, below); made with the first
  pages/        One HTML page per finished Ghost tree ([ADR-0029](adr/0029-result-pages-in-the-workspace.md)), `<ticket>-<card id>.html`; made with the first
```

`open` fails with a clear error when `.kiln/config.toml` is missing.

## Recent folders

`<local app data>/recent-folders.json` is the order in which folders were started from the Session bar, newest first, at most 32, each with the account used (`account` is left out for the first). The start box lists them, and the bar starts in the newest one when no terminal is in front.

```json
{ "version": 1, "folders": [{ "folder": "/code/app", "account": "account-6a1f" }] }
```

Written atomically. A file that does not parse reads as empty and is replaced at the next start; one with a newer `version` reads as empty and is left alone.

## Usage record

`.kiln/usage/<session id>.json` (ADR-0018) is what one Claude Session used, counted from its whole transcripts, sub-agents included:

```json
{
  "v": 1,
  "session": "01a297f1437c943970f2",
  "ticket": "kiln-12",
  "updated": "2026-12-23T10:00:00Z",
  "models": { "claude-opus-5-6": { "input": 1200, "output": 5400, "cache_write": 80000, "cache_read": 910000 } }
}
```

- A Ghost's record also has `stages`, about how many tokens each stage used, by stage name (`{"investigating": 900, "implementing": 4100}`). Older versions keep it and ignore it.
- Token counts only. `ticket` is the binding when written (an External ticket ID too), and is left out for a Scratch Session; where the Session's event log is at hand, its binding wins.
- Repeats of a message count once, with their largest values. A message belongs to the newest Session that names its transcript and had started by its time.
- Written by the Kiln that runs the Session, atomically: at most every 5 minutes while it runs, when it ends and at quit. Ended Sessions without one get it at a later start, if their transcripts still exist.
- No count ever goes down. Unknown keys are kept. A file that does not parse, or has another `v`, is left alone and its Session is "not recorded".

## Retro record

`.kiln/retro/<session id>.json` (ADR-0024) is what the retro found in one Session:

```json
{
  "v": 1,
  "session": "01a297f1437c943970f2",
  "ticket": "kiln-12",
  "ghost": false,
  "read": "2026-12-24T10:00:00Z",
  "used": 1250000,
  "difficulty": 2.3,
  "summary": "Most of the usage went on running the tests again.",
  "findings": [{ "kind": "script", "pattern": "cargo test -p <str>", "action": "Save it as a Script." }],
  "facts": { "commands": [], "usage": [] },
  "Retro": { "calls": 1, "tokens": { "input": 2, "cache_write": 900, "cache_read": 0, "output": 130 }, "cost_micros": 170 }
}
```

- `facts` holds counts and normal forms only, never prompts or output: tokens by model, agent and stage (`usage`), `output`, `context`, `expired_caches`, `commands`, `repeats`, `repairs`, `reads`, `rewrites`, `sequences`, `subagents`, `asked`, `refused`, `corrections`, `skipped_lines`. Each list keeps at most 100 entries. Files are relative to the Session's folder, else `<outside>`.
- `used` is every token the Session had used when read, by its usage record. It is read again once that has doubled.
- `difficulty` (0.0 to 5.0) and `summary` are `null`, and `findings` empty, when the answer did not fit the form. Such a Session counts as read.
- `kind` is `script`, `skill`, `hook`, `rule`, `model`, `tool` or `workflow`. `pattern` is a string of the facts, or `context`, `thinking`, `expired_caches` or `corrections`. In `summary` and `action`, words that look like secrets and absolute paths are replaced.
- `Retro` is what reading this Session cost, over all reads.
- Unknown keys are kept. A file that does not parse, or has another `v`, is left alone and its Session is not read.
- A Session run outside Kiln has a record under Claude's conversation id, with `outside`: `folder` (the folder's name only, never its path), `account` (absent for the first), `ended` (the last change of its transcript) and `missing` (facts that need Kiln's event log: `permission prompts`). A Kiln Session that resumes it is read again only once its use has doubled; the outside record is then removed.
- A Ticket's figures are added up from its Sessions' records and those of its sub-Tickets; nothing is stored for a Ticket.

### Patterns and their cards

Patterns are not stored; they are counted from the records each time. A pattern is a finding's `kind` and `pattern` (spaces collapsed). A record that shows it in its facts counts as a sighting, with a finding or without; `context`, `thinking`, a model and a sub-agent only count where a finding names them. The date is the Session's end, else `read`; the project is the Session's repository (else its folder), known only on the computer that ran it.

A card raised for a pattern (in the card log) has in `meta`: `pattern` (`"<kind>:<pattern>"`), `times` (the count when last looked at, for "Later"), `again` (`true` for the one raised after a saved fix) and `evidence` (one sighting per Session). A `script` pattern is a Script card, `skill` and `hook` are Proposal cards, and the other kinds are Decision cards with `meta.type` `retro`, `what` the kind, and options `done` and `dismiss`. A resolved card with `dismiss` silences its pattern; one with `save`, `save_project`, `save_all` or `done` lets it be raised once more if it comes back. An open card that is put aside is brought back after three more sightings.

Local app data: `<local app data>/retro-drafts/<16 hex>.md|json|txt` holds the text the model drafted for one pattern (Skill, hook, rule). An empty file is an answer that could not be used. Each pattern is drafted once; a Skill or hook card names its file, so it is needed until the card is resolved.

`<local app data>/retro-outside.json` is `{"v": 1, "since": "<RFC 3339>"}`: when **Also read Claude Sessions run outside Kiln** was switched on, as this computer first saw it. It is removed when the switch goes off. A file with another `v` is left alone and nothing outside is read.

`<local app data>/retro-outside-folders.json` is `{"v": 1, "folders": {"<conversation id>": "<full path>"}}`: the folder each Session outside Kiln ran in, which its record only names. It gives the project on this computer, and is kept when the switch goes off. A file with another `v` is left alone.

## .kiln/config.toml

| Key | Type | Default | Notes |
| --- | --- | --- | --- |
| `prefix` | string | given to `init` (default from Settings `id_prefix`) | Same rule as `id_prefix`. |
| `format_version` | integer | `1` | Versions other than 1 are refused. |
| `checks` | array of tables | none | The Workspace's own check commands, below. |

`[[checks]]` ([ADR-0015](adr/0015-workspace-check-commands.md)) names commands to read as checks, tried before the built-in ones:

```toml
[[checks]]
match = "just ci"
kind = "test"
```

`match` is the first words of a command, compared word by word after wrappers (`sudo`, `rtk`, `VAR=value`) are taken off; `kind` is `test`, `build` or `lint`. Kiln only reads the key and never runs anything in it. An entry that does not parse is skipped and named by `kiln session checks`.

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
| `working_doc` | URL or path string | optional | Overrides where the Working Doc lives (see Working Doc). Omitted when unset. |
| `repo` | string | optional | The repository the Ticket's work is in: a `[[repos]]` name in Settings, or an absolute path for one that has no name yet (ADR-0020). Without it the nearest parent's counts. Omitted when unset; a value that is not text reads as unset and stays in the file. |

The label `agent-ready` (compared ignoring case) only asks for a Ghost. It counts once the user allowed it, which is kept in `ticket_prefs.json`, never in the file.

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

### Working Doc

A Ticket's Working Doc is the document its agent works from (ADR-0004). Where it lives, first match wins:

1. The Ticket's `working_doc` key, when set and not blank. A value containing `://` is a URL (`http`, `https` or any scheme) and is opened in the system browser. Anything else is a path: relative paths are resolved against the Workspace root, absolute paths are used as they are. The file need not exist yet. A path ending in `.html` or `.htm` is an HTML doc; any other extension is markdown.
2. `tickets/<id>/doc.md`.
3. `tickets/<id>/doc.html`.

"Create Working Doc" writes `tickets/<id>/doc.md` containing `# <title>` (or the file named by a path override, or nothing when the override is a URL). An existing file is never overwritten. Writing `working_doc` follows the Ticket round-trip rules: only that key's line changes, and the key is appended when absent.

Markdown Working Docs open in a viewer tab beside the terminals. The viewer edits the file in place by replacing exactly one source byte range, so every other byte (line endings, frontmatter, unknown syntax) stays identical:

- Task-list checkbox: the single `x` or space between the brackets.
- Paragraph or heading at the top level of the document: the block's whole source (for a heading that includes the `#` marks), without its trailing line break.
- List item at the top level: the item's own text, after the list marker and checkbox and before any nested list.
- Replacement text keeps the file's line ending (CRLF files stay CRLF). Code blocks, tables, quotes and everything inside a quote are shown but not edited.
- A write is refused, and the file re-read, when the file changed on disk since the viewer loaded it.

Attaching a Session result (8.1) appends one section to the Working Doc, with an append that never rewrites existing bytes (the file is opened for append):

```
## Result: Session 01a297f1437c (2026-12-21 10:05)

<the agent's final message, in full>

Duration 5m 03s, 3 files changed (+40 -5), exit 0
```

The heading carries the Session's 12-digit short ID and the time the Session ended, in UTC. A blank line is added before the heading only as far as needed (none when the file already ends in one), in the file's own line ending (CRLF files stay CRLF). Attaching the same Session again changes nothing (the heading is already there). With no Working Doc, `tickets/<id>/doc.md` (or `external/<ID>/doc.md`) is created first as for "Create Working Doc". When the Working Doc is HTML or a URL it is never touched: the section goes to `results.md` beside it (`tickets/<id>/results.md`, `external/<ID>/results.md`), created with `# Results: <title>` when new, and the app and `kiln session attach` report that path. A Scratch Session has no Working Doc, so it cannot attach.

HTML Working Docs open in a webview window of a helper process of the same binary (`kiln-desktop --webview-window <file>`, ADR-0003). `external/<ID>/doc.md|html` is the Working Doc of an External ticket (no override key).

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

### Acceptance criteria

See ADR-0033. The task lines (`- [ ]`, `- [x]`) under a heading `Acceptance criteria` in the body (any level and case), up to the next heading of the same or a higher level, are the Ticket's criteria; nested ones count, task lines elsewhere and in code blocks do not. With several such headings they are numbered from 1 through all of them in file order. `kiln ac` changes only the character between the brackets (`x` to tick, a space to untick): no frontmatter key changes, `updated` included. A click on a criterion in the app changes the same one character, and nothing when the criterion's text is no longer what was shown.

A plan is read from these files each time and is not stored: a Session on a Ticket shows the plan of that Ticket's `parent`, else of the Ticket itself. Its phases are the sub-Tickets in number order, Done ones included; its sub-phases are their criteria. A Ticket without parent, sub-Tickets or criteria has none. A sub-Ticket that cannot be read or parsed stays listed as "Criteria could not be read"; its `parent` line, else its ID (`<parent>.<n>`), says whose it is.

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

## External ticket stub

`<workspace>/external/<ID>.md`, where `<ID>` is the External ticket ID as written (`UX-692`): ASCII letters, digits, `-` and `_`, starting with a letter or digit, at most 64 characters (it is a file name). Same file format as a Ticket (YAML frontmatter, then a free-form markdown body) with the same round-trip rules: unknown keys and the body are kept byte for byte, and only the keys whose value changed are rewritten. A stub is never synced with the external tracker, and it does not list its Sessions (they come from the index).

| Key | Type | Written | Notes |
| --- | --- | --- | --- |
| `id` | string | always | The ID; falls back to the file name when absent. |
| `url` | string | when known | From the Settings URL template of the prefix (`{id}` replaced). Empty or absent when there is none. |
| `title` | string | optional | Typed by the user; shown on header chips. |
| `created` | RFC 3339 timestamp, UTC | always | When Kiln made the stub. |

```markdown
---
id: UX-692
url: 'https://linear.app/acme/issue/UX-692'
created: 2026-12-21T10:00:00Z
---
Free notes.
```

Kiln creates the stub the first time a Session binds to the External ticket (at start, or when a Scratch Session binds, or after a rebind), without ever overwriting an existing file, so the call is idempotent and safe from several processes. A stub the user deletes comes back while a Session on it is still being read. Files in `external/` that are not `<ID>.md` with a valid ID (folders such as `external/<ID>/`, other extensions, names starting with `.`) are not stubs.

## Duplicate IDs

After a git sync two files can claim the same Ticket ID (the `id` key, or the file name for legacy files). `Index::sync` and `Index::rebuild` detect this and call `ticket::renumber_duplicates`, which holds `.kiln/lock` and applies these rules:

- The Ticket with the earliest `created` keeps the ID. A tie goes to the lexicographically smaller file name. Every other Ticket in the group is renumbered.
- A renumbered top-level Ticket gets the next ID from `.kiln/counter` (IDs already used by any file are skipped). A renumbered child gets the next free child number under its parent.
- The file moves to `tickets/<new id>.md`, its `id` key is updated, `updated` is bumped and a comment `kiln: renumbered from <old> to <new>: duplicate ID after sync` is appended. Every other byte of the file is kept (round-trip rules above).
- Children: when the parent ID is itself a duplicate group, the renumbered child of that group (a Ticket that also lost its own duplicate-ID tie) follows the renumbered parent: it gets an ID under the parent's new ID and its `parent` key is rewritten to it. This applies recursively (grandchildren). Children whose own IDs are not duplicated cannot be told apart by side, so they stay with the Ticket that kept the ID.
- References are not rewritten. A `blocks`, `parent`, `discovered_from` or `blockedBy` entry in any other Ticket that names a duplicated ID is ambiguous, so it keeps pointing at the Ticket that kept the ID. Those other files are never touched.
- Files that fail to parse are ignored by renumbering. A second sync finds no duplicates and changes nothing.

## Index

The SQLite index lives at `<local app data>/index/<hash>.sqlite` (`KILN_DATA_DIR` overrides the data folder; `<hash>` is a 64-bit FNV-1a hash of the canonical Workspace path, one file per Workspace). It is derived data: deleting it loses nothing. Delete it only while no Kiln process is running: Kiln itself never deletes or replaces it, and rebuilds a corrupt or other-version index in place (another connection may have it open). `<hash>.sqlite.lock` beside it is an empty file, locked while a process opens the index; it may stay.

- Schema version 6 (3 added `sessions.pid`, 4 added `externals`, 5 added `snapshots`, 6 added `sessions.account`, the further Claude account's id or null; version 2 to 5 indexes are migrated in place, keeping their read offsets). Tables: `meta` (`schema_version`), `sessions` and `session_files` (see Sessions below), `snapshots` (see Git snapshots below), `externals` (one row per External ticket stub: file name, ID, URL, title, created as Unix seconds, file mtime and size; filled by `sync` like `tickets`; a stub that does not parse is left out), `tickets` (one row per file: ID, title, state, priority, parent, created/updated/closed as Unix seconds, file mtime and size), `labels`, and `edges` (`from_id`, `to_id`, `kind` = `blocks` | `parent` | `discovered_from`). `A.blocks: [B]` is the edge `A -> B` (`blocks`); legacy `blockedBy: [X]` on Y is `X -> Y` (`blocks`); `parent` is `child -> parent`; `discovered_from` is `ticket -> source`.
- Schema version mismatch, a failed integrity check, or a file that is not a database: the file is deleted and recreated, and the next `sync` re-reads every Ticket file.
- `sync` re-reads files whose size or modification time changed (and any file modified in the last 2 seconds), and drops rows of removed files. Files that do not parse are reported and left out.
- Done Tickets older than Settings `done_retention_days` (by `closed`, else `updated`) are hidden by `list` unless asked for; they are never deleted.
- `IndexService` watches `tickets/` (debounced 200 ms) and runs `sync` after changes.

## Search index

`<local app data>/search/<hash>.sqlite`, with the same `<hash>` and `.lock` file as the ticket index. It is a separate file, because it is much larger. It is derived data: deleting it (with no Kiln running) loses nothing, and `kiln search --rebuild` empties and refills it.

- **Schema version 1.** Tables: `meta` (`schema_version`, `complete`), `sessions` (one row per Session of the Workspace: ID, Ticket, Ticket as logged, title, folder, start and end in Unix milliseconds), `files` (per Session and file read: path, source = event log or transcript, byte offset, whether the log belongs to another Workspace), `pieces` (Session, source file, kind, time, text) and the FTS5 table `pieces_fts` over `pieces.text` (`unicode61 remove_diacritics 2`, `secure-delete`).
- **Versions.** A corrupt file or one with an older version is emptied in place and refilled. A file with a newer version is never touched: that Kiln refuses to search and says to update. Kiln versions without search do not open the file at all.
- **What is in it**, at most 8 KiB a row: from the event logs, main-agent prompts (`prompt`), shell commands (`command`), the files a Session read or changed (`file`), each turn's `last_assistant_message` (`reply`) and the Session's Ticket ID and title (`ticket`); from the transcripts the main agent's other text blocks (`reply`), taken only within a minute of the Session's own start and end. No thinking, tool output or file contents.
- **Nothing is kept longer than its source.** A removed event log takes its Session with it. A removed transcript (Claude Code's `cleanupPeriodDays`) takes its rows with it at the next sync.
- **Sync** runs when a search starts, newest files first, from the stored offset of each file, one transaction per log or per 4 MiB of transcript, so it can be stopped. `complete` is `0` until everything there was is in.

## Session browser

Local app data, temporary: `<local app data>/browser/<session id>/` holds `profile/` (the browser's throwaway profile) and `mcp.json` (passed to Claude Code as `--mcp-config`; one server, `playwright`, the Settings command plus `--cdp-endpoint http://127.0.0.1:<port>`). The folder is removed when the browser is killed; if Windows still holds a file in it after 2 s, the removal is retried in the background for up to 5 minutes, and a folder left when Kiln exits stays. Nothing reads it back; the screencast panel keeps its frames in memory only. ADR-0008.

## Page screenshots

Local app data, never part of a Workspace (they can show private data): `<local app data>/page-shots/<session id>/` holds PNG pictures of the visible part of the pages the Session opened in its browser, and `index.json`:

```json
{"version":1,"pages":[{"url":"http://localhost:3000/settings","width":800,"height":600,"first":{"file":"0-first.png","ts":"2026-12-23T10:00:00.25Z","bytes":18234},"latest":{"file":"0-latest.png","ts":"2026-12-23T10:05:00.5Z","bytes":18410}}]}
```

- One entry per address and picture size. The address has no query, fragment or user name, is at most 300 characters, and only `http`, `https` and `file` pages are kept.
- `first` is the first picture of the Session and is never replaced. `latest` is absent until a different picture comes; a picture equal to the last one is not kept.
- A picture is taken when a loaded page has not changed for 1 s, at most once every 3 s per page. A page that never rests has none.
- At most 20 addresses and 100 MB of pictures a Session; what would go over is not kept.
- `first` and `latest` are a before and after pair only when the Session changed a file between their times (File activity).
- A folder whose `index.json` is older than the git snapshots' prune age (twice `done_retention_days`, at least 7 days) is removed when a Session browser's capture starts.
- Readers leave out pictures whose files are gone, and treat a damaged index or another `version` as empty without writing over it.

## Event log

Local app data, never part of a Workspace. One spool file per Session: `<local app data>/events/<session id>.jsonl` (`KILN_DATA_DIR` overrides the data folder). Session IDs are 20 lowercase hex digits (12 of Unix milliseconds, 8 random), so they sort by start time; the hook accepts only ASCII letters, digits, `-` and `_`. One JSON object per line, UTF-8, `\n`-terminated, append-only. Readers skip and count lines that are not valid events, leave an unfinished last line for the next read, and resume by byte offset. A line with another `v` is skipped.

Hook line, written by `kiln-hook` (one `write` of one whole line):

```json
{"v":1,"ts":"2026-12-21T10:00:00.250Z","session":"01a297f1437c943970f2","payload":{"session_id":"abc","hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"}}}
```

- `ts`: RFC 3339 UTC with milliseconds. `session`: the `KILN_SESSION` ID.
- `payload`: the Claude Code hook JSON, verbatim apart from whitespace outside strings (so the line stays one line). If stdin is not a JSON object (it must start with `{`, end with `}`, balance brackets and close its strings) it is stored as a JSON string. A payload of 4 MiB or more is replaced by `{"kiln_truncated":true,"bytes":N}`. Empty stdin writes nothing.
- Without `KILN_SESSION` or `KILN_DATA_DIR`, or with an unsafe session ID, the hook does nothing. Failures to write are swallowed (best effort: one line in `<data>/hook-errors.log`).
- Event type comes from `hook_event_name`: `SessionStart`, `UserPromptSubmit` (`prompt`), `PreToolUse` (`tool_name`, `tool_input`), `PostToolUse` (also `tool_response`, summarised to 200 characters), `PostToolUseFailure` (`tool_name`, `tool_input`, `error`, `is_interrupt`), `PermissionRequest` (`tool_name`, `tool_input`), `Notification` (`message`, and `notification_type` when present, e.g. `permission_prompt`, `idle_prompt`), `Stop`, `SubagentStop`, `SessionEnd` (`reason`); anything else is an unknown event, kept raw. An event is tagged sub-agent when the type is `SubagentStop` or the payload has a non-null `agent_id`, `subagent_id` or `parent_tool_use_id`, or `is_sidechain: true`.

Kiln line, written by Kiln itself, same envelope with `kiln` instead of `payload`:

```json
{"v":1,"ts":"2026-12-21T10:00:00.000Z","session":"01a297f1437c943970f2","kiln":{"type":"session_started","binding":{"kind":"scratch"},"workspace":"/canonical/workspace","cwd":"/work/repo","agent":"claude","branch":"ux-12-fix","pid":4242}}
```

- `session_started`: written before the terminal is spawned (and before the start snapshot). `binding` is `{"kind":"ticket","id":"kiln-12"}`, `{"kind":"external","id":"UX-12","url":"..."}` or `{"kind":"scratch"}`. `workspace` is the canonical Workspace root the Session belongs to; `branch` is `git rev-parse --abbrev-ref HEAD` of `cwd` at start, or `null`. `pid` is the process ID of the Kiln process that started the Session (absent in logs written before 5.2). Logs written before [ADR-0010](adr/0010-sessions-are-numbered-terminals.md) may carry a `worktree` field, which is ignored. `resumed_from` (optional, absent for a new conversation; older versions ignore it) is the agent conversation ID the Session was started with `--resume` on ([ADR-0017](adr/0017-restore-last-sessions.md)); the resumed Session is a new one.
- `session_account`: `{"type":"session_account","account":"work"}`. Written after `session_started` when the Session runs in a further Claude account ([ADR-0019](adr/0019-claude-accounts.md)); `account` is its id in `[[accounts]]`. Without this line the Session is in the first account. Older versions skip it.
- `session_ghost`: `{"type":"session_ghost"}`. Written after `session_started` (and `session_account`) when the Session is one step of a Ghost ([ADR-0021](adr/0021-ghost-sessions.md)): it has no terminal and no number. It ends with `session_ended`. Each step is its own Session; a resumed one carries `resumed_from`. Older versions skip the line.
- `terminal_attached`: `{"type":"terminal_attached","terminal":3}` (the terminal's number in that Kiln process).
- `terminal_exited`: `{"type":"terminal_exited","code":0}` (`code` may be `null`).
- `terminal_closed`: `{"type":"terminal_closed"}`. Written before Kiln stops a Session's still-running terminal (closed by hand, or Kiln quitting). The Session ends with reason `terminal closed`, and the `terminal_exited` that follows has `code: null`: the status of a killed process (non-zero on every OS) is not the Session's outcome. Older versions skip this line.
- `start_failed`: `{"type":"start_failed","error":"..."}`.
- `session_rebound`: `{"type":"session_rebound","binding":{"kind":"ticket","id":"kiln-3"}}`. The Session's binding becomes `binding` (same shapes as in `session_started`). Written when a drift card is resolved with `rebind` or `discovered`; folding the log in order gives the same binding after an index rebuild.
- `snapshot_taken`: `{"type":"snapshot_taken","kind":"start","repo":"/work/repo","common":"/work/repo/.git","head":"<sha>","tree":"<sha>","commit":"<sha>"}`. `kind` is `start` or `end`; `repo` is the root of the working tree, `common` its shared git dir (where the objects and refs live), `head` the `HEAD` commit at that moment (`null` in a repository without commits), `commit` the snapshot commit. Written by Kiln before the agent is spawned (start) and when the Session is found ended (end). The first line for a (Session, kind) wins.
- `snapshot_failed`: `{"type":"snapshot_failed","kind":"end","error":"..."}`. Git failed; the Session has no diff for that end, and Kiln does not retry. A Session outside a git repository logs neither line.
- `worktree_listed`: `{"type":"worktree_listed","root":"/work/repo"}`. The Session's diff lists the worktree at `root` ([ADR-0032](adr/0032-session-diff-per-worktree.md)). Written by Kiln the first time an edit tool of the Session's Claude succeeded in it (`PostToolUse` of `Edit`, `MultiEdit`, `Write` or `NotebookEdit`) or one of its commands changed it (looked at when the turn ends and when the diff is opened), and again after `session_started` in a Session that resumes a conversation, for what the Sessions before it listed. A removed worktree stays in the log and is left out of the diff. Older versions skip the line.
- `session_ended`: `{"type":"session_ended","reason":"stale"}`. Written by Kiln when it ends a Session on its own (see Sessions, "stale"); the Session is `ended` with that reason.

### Agent settings file

When Kiln starts a Session whose agent command is `claude` (program name `claude`, any extension), it adds `--settings <local app data>/agent/claude-settings.json` (`claude-settings-full.json` for full output, see `claude_folding`) and does not touch the user's own Claude settings. The file registers `kiln-hook` (absolute path of the binary next to the running Kiln executable, forward slashes) for `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure`, `PermissionRequest`, `Notification`, `Stop`, `SubagentStop` and `SessionEnd`; `PreToolUse`, `PostToolUse`, `PostToolUseFailure` and `PermissionRequest` carry `"matcher": "*"`. `kiln-hook` prints nothing for the last two of those, so Claude Code's own prompt is unchanged:

```json
{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"\"/path/to/kiln-hook\""}]}],"Stop":[{"hooks":[{"type":"command","command":"\"/path/to/kiln-hook\""}]}]}}
```

It is rewritten (atomically) only when its content changes. Other agent commands get no extra arguments. The agent's terminal gets `KILN_SESSION` (Session ID), `KILN_DATA_DIR` and `KILN_CONFIG_DIR` (resolved), `KILN_WORKSPACE` (Workspace root) and, for a Ticket Session, `KILN_TICKET`. With `trim_output` on it also gets `KILN_TRIM_OUTPUT_CHARS` (the value of `trim_output_chars`).

### Saved outputs

After a `Bash` or `PowerShell` call that succeeded with more than `KILN_TRIM_OUTPUT_CHARS` characters of `stdout` and `stderr`, `kiln-hook` writes the whole output to `<local app data>/output/<session>/<n>.txt` (`<n>` counts up from 1) and answers `PostToolUse` with `hookSpecificOutput.updatedToolOutput` (`stdout`, `stderr`, `interrupted`, `isImage`). The file is `stdout`; when `stderr` alone is over the limit, a line `[stderr]` and `stderr` follow. When Claude Code had already saved the output itself (`persistedOutputPath`), that file is the source. The event log keeps the response as received.

Nothing is trimmed, and nothing said, for images, output with a NUL byte, a command that names a file under `output/`, or when the file cannot be written. A command that exits non-zero raises `PostToolUseFailure`, whose result Claude Code does not let a hook replace.

Files may hold secrets; they have the same permissions as the event log. At each Session start those older than 7 days are removed, then the oldest until at most 500 MB are left.

A Ghost's step gets `--settings <local app data>/agent/ghost-settings-<session>.json` instead (see [Ghost step files](#ghost-step-files)): the same hooks and no status line. Because it starts with `--setting-sources project,local`, the file also holds the `permissions.deny`, `permissions.ask`, `autoMode`, `sandbox`, `env` and `apiKeyHelper` of its account's `settings.json`. A rule's path starting with one `/` and a relative path of `sandbox.filesystem` start at the account folder there, so they are copied as absolute paths. `permissions.deny` also has `Edit` rules for the worktree's `.claude/settings.json`, `settings.local.json`, `skills` and `commands`. `claudeMdExcludes` names the `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `.claude/CLAUDE.md`, `.claude/AGENTS.md` and `.claude/rules/**` of every folder above the worktree: Claude Code loads those as project memory, the user's `~/.claude/CLAUDE.md` among them when the worktree is under the home folder. Characters of a folder name that a pattern would read are written as `?`.

### Claude accounts

The first account is `CLAUDE_CONFIG_DIR` of Kiln's environment, else `~/.claude`; Kiln only reads it. While `first_account_removed` is set, what would use it (new Sessions, Ghosts, Retro) uses the first of `[[accounts]]`; a resumed Session of its stays on it. A further account's config folder is `<local app data>/accounts/<id>`, or its `dir` (a relative one is in local app data). Its Sessions' terminals get `CLAUDE_CONFIG_DIR` and, like its `claude auth` commands, not the `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` or `CLAUDE_CODE_OAUTH_TOKEN` of Kiln's environment. Login keys of `settings.json` (`apiKeyHelper`, `forceLoginOrgUUID`, and those three and `CLAUDE_CONFIG_DIR` under `env`) are left out of the copy, and the copy's `plugins/installed_plugins.json` and `known_marketplaces.json` name the account's own folder where the first's name theirs. Before each such start:

- `skills`, `agents`, `commands`, `rules` and `output-styles` are links to the first account's (junctions on Windows). A folder that cannot be followed as a link, or already holds files, is copied like the files. `plugins` is always copied: Claude Code stores absolute paths below the account's own folder in it.
- `settings.json`, `keybindings.json`, `CLAUDE.md` and the files it includes by relative path (inside the folder) are copied when they differ from the last copy. Changed on both sides: the first account's wins and the other is kept as `<name>.kiln-backup` (`-2`, `-3` … after that), except inside `.git`. A copy whose source is gone is removed if unchanged.
- `mcpServers` of the first account's `.claude.json` is written into the other's, its other keys kept, unless a Claude runs there (`sessions/<pid>.json` of a live process).
- Never shared: `.credentials.json`, `projects/`, `history.jsonl`, the rest of `.claude.json`.

`<folder>/.kiln-share.json` records the copies: `{"version":1,"files":{"settings.json":"<SHA-256>"},"mcp":true}`. A damaged file or another version counts as empty, so differing files are backed up before they are replaced.

### Primer file

Local app data: `<local app data>/primers/<session id>.md` (`KILN_DATA_DIR` overrides the data folder). Kiln writes it (atomically, best effort) before it spawns the agent's terminal, from the Session's binding; files older than 7 days are removed when a Session starts. Markdown, UTF-8, at most about 3 KiB. Sections, in order: a first line naming the Ticket (or External ticket, or saying the Session is Scratch); for a Ticket Session its state, priority, labels, unfinished blockers and parent, then `## Ticket` with the first 1024 characters of the body (the `## Comments` section is left out; a cut body says `run kiln show <id>`); `## Working Doc` with `tickets/<id>/doc.md` or `doc.html` when that file exists, else the URL of the Ticket's `working_doc: <url>` frontmatter key (read-only for now, unknown to the Ticket model and preserved as any unknown key); `## Scripts` with `<name>: <description> (machine: <tag>)` per `scripts/*.md` (from its frontmatter; the section is omitted when the folder is empty) and the paths of the Scripts and the `kiln-scripts` skill; `## How to use Kiln` (`kiln show`, `kiln ready`, `kiln update`, `kiln comment`, `kiln close --reason`, and `kiln ac` when the Session's plan has acceptance criteria). `## Code comments` (only when `no_comment_repos` names an existing folder, for any Session) lists those folders, after the Scripts and before `## How to use Kiln`; it counts towards the cap like that section. Over the cap the body shrinks first, then the Scripts list, and as a last resort the text is cut with a note. External ticket Sessions get the ID and URL; Scratch Sessions a short note and the Scripts.

A Session with the [Kit](#the-kit) also gets four lines, before `## Code comments`: which agent to use for search, commands, building and reviewing, to report repeated work with `kiln propose`, to raise with `kiln propose script --file <draft> --why "..."` a slowdown or block of its own, one a sub-agent reported, or a rebuild another agent would need, and to keep reports short. The Kit's finder, runner and reviewer have no card tool: they name a slowdown or block in their report instead.

### The Kit

A Claude Code plugin named `kiln`, built into Kiln (`crates/core/kit/`): `.claude-plugin/plugin.json` and `agents/finder.md`, `runner.md`, `builder.md`, `reviewer.md`. Kiln writes it when it starts a Claude Session and passes it with `--plugin-dir`; a Ghost's step gets none. Nothing is installed in the user's Claude setup.

- Folder: `<local app data>/kit/<version>/` when every file is as built, else `<version>-<hash of the contents>/`.
- Each agent's `model:` is its job's `[models]` key: `search`, `run`, `build`, `review`.
- An agent is left out when the account's `agents/` folder, or a `.claude/agents/` from the Session's folder up to its repository root, has one of the same `name:`. The Primer then names that one (`finder`), else the Kit's (`kiln:finder`).
- `<Workspace>/.kiln/kit/agents/<name>.md`, the user's copy, replaces Kiln's file as a whole, `model:` included ([ADR-0025](adr/0025-kit-copies.md)). It needs frontmatter with that `name:` and a `description:`, else it is reported and Kiln's file is used. The manifest cannot be replaced.
- `<local app data>/kit/overrides.json` holds Kiln's own text of each copied file as last seen: `{"version":1,"bases":{"<workspace>":{"agents/finder.md":"<text>"}}}`. A damaged file counts as empty; a newer version is left alone. When Kiln's text differs from it, an info card (`meta`: `{"type":"kit_override","file":...,"base":...}`) shows both.

At `SessionStart` (matched by `"hook_event_name":"SessionStart"` in the payload) `kiln-hook`, after spooling the event, prints one line to stdout, the Claude Code shape for added context, and exits 0 as always:

```json
{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"<the Primer, JSON-escaped>"}}
```

No other event prints. A missing or blank Primer file prints nothing; it is read up to 64 KiB.

### Sessions

A Session is one agent run in one terminal, bound to exactly one of a Ticket, an External ticket or Scratch. States:

| State | Entered when |
| --- | --- |
| `starting` | `session_started` is logged. |
| `running` | the first hook event arrives. |
| `ended` | the main agent's `SessionEnd` event (not one with reason `clear` or `resume`: the Session goes on), `start_failed`, `terminal_closed`, `terminal_exited` or `session_ended` (`stale`), whichever comes first (an exit code arriving later is still recorded). |

Binding: a Session started on a Ticket keeps it. A Scratch Session binds to an External ticket at its first main-agent `UserPromptSubmit`: the first match of `\b(PREFIX)-\d+\b` (case-insensitive, prefixes from Settings `external_prefixes`) in the prompt, else in the `branch` recorded at start. The ID is written with the prefix as spelled in Settings and the URL is the template with `{id}` replaced. A `session_rebound` line changes the binding at that point in the log. Later prompts never rebind a Scratch Session that already has one; `UXX-1`, `aUX-1` and `UX-12abc` do not match. Sub-agent events never bind.

Stale: a Session that is not `ended` is ended with reason `stale` on a sync (a `session_ended` line is appended, so a rebuild agrees) when either its Kiln process (`pid` of `session_started`, not the syncing process itself) is no longer running, or the syncing process is the Kiln app that started it, the Session's terminal no longer exists in that app, and its log file has not been written for 10 minutes. The CLI never applies the terminal part, since it has no terminals. A rebuild (`rebuild_sessions`) never ends Sessions as stale.

Drift: for a Session bound to Ticket A or an External ticket (never Scratch) core looks at main-agent events when it ingests them (sub-agent events never count): a `UserPromptSubmit` whose text names a different existing Workspace Ticket (`<prefix>-<n>[.<n>...]`) or External ticket and not A; the git branch (`git rev-parse --abbrev-ref HEAD` in `cwd`, 2 s limit, checked once per sync that saw a `Stop`) when it differs from the branch at start and names another ticket and not A; a `PreToolUse` `Bash` command that runs `kiln update`, `kiln comment`, `kiln close` or `kiln ac` on another existing Ticket outside the plan of A (that plan's parent Ticket and its sub-Tickets, see "Acceptance criteria"). Each raises a Decision card (see Cards), never blocks the agent, and is raised at most once per (Session, other ticket) while a card for it is open or was resolved with `keep`. A rebuild raises no cards.

Index tables (derived, rebuilt from the logs): `sessions` (one row per Session of any Workspace, with its `workspace` key and the counters shown by `kiln session show`) and `session_files` (per log: byte offset read so far, and whether the log belongs to another Workspace). `sync_sessions` reads only the bytes after the stored offset, and drops rows whose log is gone. Detection depends on the Settings prefixes at the time a prompt is read; rebuilding applies the current ones.

## Git snapshots

A snapshot is a commit whose tree is a Session's working tree at start or end (docs: ADR-0005). It is built without touching the user's repository state: a temporary index file next to the real one (`<git dir>/kiln-snapshot-<pid>-<n>.index`, deleted afterwards) starts as a copy of the real index (`git read-tree HEAD` when there is none), then `git add -A` (`.gitignore` respected, untracked files included), `git write-tree`, and `git commit-tree <tree> [-p HEAD] -m "kiln snapshot <session> start|end"` with author and committer `Kiln <kiln@localhost>`. Git runs with `core.fsmonitor=false`, `commit.gpgsign=false` and no prompts.

- **Refs**: `refs/kiln/sessions/<session id>/start` and `.../end` in the repository's shared git dir keep the commits alive. They are not branches or tags. `kiln git prune` (and the app, for Sessions that ended more than twice `done_retention_days` ago, at least 7 days) deletes them.
- **Index table** `snapshots`: `session`, `kind`, `repo`, `common`, `head`, `tree`, `commit_id` (empty for a failed attempt), `error`, `ts`; primary key (`session`, `kind`). Derived from the log lines above; a rebuild restores it.
- **Diff view patches** (7.2) are the same diff for one file with the whole file as context (`--unified=100000`), parsed by core into hunks of lines with old and new line numbers; context runs longer than the three lines kept on each side collapse behind an expandable gap. A binary file has no hunks; the viewer shows `binary file changed (size a -> b)` from `git cat-file -s`.
- **Diffs** are `git diff -M <from> <to>` on those commits (`--name-status -z` and `--numstat -z` for the file list: status `A`, `M`, `D` or `R`, added and removed lines, binary files without counts). A running Session is diffed against a live snapshot that no ref keeps.

## File activity

The file activity log of a Session (7.2) is derived from its event log and never stored: the app and `kiln activity` read the log from a byte offset and keep the result in memory, so only appended lines are parsed (a log that gets shorter is read again from the start). Nothing about it is persisted in the index or ui.json.

Each `PreToolUse` or `PostToolUse` line of a known tool gives one entry `{ts, last_ts, kind, path, detail, tool, subagent, count}`:

| Tool | Kind | Notes |
| --- | --- | --- |
| `Read` | `read` | `tool_input.file_path` |
| `Edit`, `MultiEdit`, `NotebookEdit` | `edited` | `file_path` (`notebook_path` for notebooks) |
| `Write` | `edited`, or `created` | `created` when the `PostToolUse` `tool_response.type` is `create`, or when the Session's diff adds the file |
| `Glob`, `Grep` | `searched` | no `path`; `detail` is the pattern, with ` in <folder>` when the call named one |
| `Bash`, `PowerShell` | `command` | no `path`; `detail` is the command with whitespace collapsed, cut to 80 characters. Commands are not parsed for files. |

Other tools are ignored. A `Pre` and the `Post` or `PostToolUseFailure` of the same call (same tool and input) are one entry; a call that never got its `Post` (denied, or still running) still shows. After the diff is known, edits to a file the diff deletes become `deleted`. Consecutive identical steps (same kind, path, detail, tool and sub-agent flag) are merged into one entry with a `count`. Entries from a sub-agent have `subagent: true`.

Paths use `/`. They are relative to the repository root of the Session's start snapshot (its folder outside git); relative paths from the agent are taken from the Session's `cwd`; `.` and `..` are resolved; a path outside the root stays absolute. Windows drive paths match case-insensitively, and `\` and `/` are equivalent.

## Timeline

Derived and not stored: built from the event logs, the digest (check runs) and the card log each time it is asked for. No git call and no model. It covers every Session bound to the Ticket now, so a rebound Session brings its whole history. Entries are oldest first, at most the newest 2,000.

- Session started, and ended when it has. A missing log leaves only these and the decisions, and so does one that cannot be read, whose Session is then named as unreadable.
- A prompt of the user, cut after 400 characters.
- Edits: the files of the edits of one Session between two of its other entries, at the time of the first. Failed edits, reads, searches and other commands are left out.
- A check run, at the time it started.
- A commit: a `git commit` part of a command. Hash and subject come from git's `[branch hash] subject` line, the hash alone from the `ok hash` that `rtk` prints. A successful one that printed neither is "committed" without a hash, when the command's exit proves it. A commit made outside an agent is not in the logs.
- A decision raised with `kiln decide`, asked and answered.

## Proof of checks

Which tests, builds and lints a Session ran, and what they showed. Derived from the event log (read once, from a byte offset) and never stored.

- A call of `Bash` or `PowerShell` is split into its commands; wrappers (`VAR=value`, `sudo`, `time`, `timeout N`, `nohup`, `env`, `rtk`, `rtk proxy`) are skipped and `bash -c`, `sh -c`, `powershell -Command`, `pwsh -c` and `cmd /c` are read one level deep. Heredoc bodies are ignored.
- Test: `cargo test`, `cargo nextest run`, `npm|pnpm|yarn test` and `run test*`, `vitest`, `jest` (also through `npx`, `pnpm exec`), `pytest`, `python -m pytest`, `go test`, `dotnet test`. Build: `cargo build`, `cargo check`, `npm|pnpm|yarn build` and `run build*`, `tsc`, `go build`, `dotnet build`. Lint: `cargo clippy`, `cargo fmt --check`, `eslint`, `ruff check`, `go vet`, `npm|pnpm|yarn run lint*`. `--help`, `--version`, `--list` and `--no-run` are not runs, nor are options that only list, configure or compile (`pytest --collect-only`/`--co`, `go test -c`, `jest --showConfig`/`--clearCache`, `dotnet test --list-tests`). `[[checks]]` come first.
- Outcome: `pass`, `fail`, `running`, `stopped`, `unseen` (it ran, the result was not seen).
- The exit is the check's own when the call succeeded and only `&&` follows the check (and no `||` precedes it), or when the call failed with an `Exit code`, the check is the only one in it and it is the last command (not piped or in the background). `ruff check --exit-zero` never passes by its exit.
- `fail`: a failure printed by the tool, a failed count, or its own exit. `pass`: its own exit; or printed counts without a failure, when the output has no error line and was not sent to a file, the background or a filter that can hide a failure (only `tail`, `cat`, `tee`, `Out-String`, `Select-Object -Last` and a `grep` for the result lines are trusted; with `2>&1`, `cargo test` output through `grep` must also keep `error` lines). Everything else is `unseen`; in particular `cargo test | head` never passes.
- Counts are read from the printed lines of cargo test (all `test result:` lines added up), nextest, vitest, jest, pytest, dotnet test and their `rtk` forms. `go test` prints none. Checks in one call that print the same format get no counts.
- Output comes from `tool_response` or `error`; with `persistedOutputPath`, from the last 64 KiB of that file, and counts that arrive line by line are then not used.
- A background command is `running` until its output file ends in `[exited with code N]`, prints a failure or a final summary (nextest, vitest, jest, pytest). Once a `Stop` no longer lists its task, or the Session ends, without that line, a partial count is not a pass. `TaskStop` gives `stopped`; a missing file `unseen`. Only paths named in the Session's own log are read.
- A call with a permission prompt and no result was refused and is dropped; any other call left without a result at the end of a turn is `unseen`.
- Scope: `<repository folder>/*`, with a subfolder when the command ran in one (`<repository>/<folder>/*`), `<repository>/<path>`, `<repository>: <package>` or `<repository>: "<filter>"`.
- `changed_after`: files the Session, sub-agents included, edited in that repository since the run started; at least 1 after `git checkout`, `switch`, `pull`, `merge`, `rebase`, `reset`, `restore` or `stash`.

## Warnings

Derived from the event logs with the same read as "Proof of checks"; only what the user has not seen, and the IDs of what they have, are stored (see "Inbox file"). They are advisory: nothing is blocked, and a warning can come after the command ran.

- Destructive commands, main agent and sub-agents alike, split as for checks (heredoc bodies are read only for databases):
  - `git`, past `-C` and `-c`: `reset --hard`; `checkout` with `--`, `.`, `-f` or a path (a single word is a path only when it is a file in the command's folder); `switch -f`/`--discard-changes`; `restore` unless only `--staged`; `clean -f` without `-n`; `stash` except `list` and `show`; `push` with `--force*`, `-f`, `--delete`, `--mirror` or a `+` refspec, without `--dry-run`; `branch -d`, `-D`, `--delete`; `worktree remove --force`.
  - Files: `rm` with a recursive flag, `Remove-Item` and its aliases with `-Recurse` (not with `-WhatIf`), `rd /s`, `del /s`, `find -delete`. Not when every target is inside `target`, `node_modules`, `dist`, `build`, `.next`, `__pycache__` or the system's temporary folder.
  - Databases: `DROP TABLE|DATABASE|SCHEMA` or `TRUNCATE` in the arguments or heredoc of `psql`, `mysql`, `sqlite3`, `sqlcmd`.
- State: `asked` (no result yet), `ran`, `failed`, or `not_run` (the turn ended without a result, so it was refused; not listed). A Session cut off mid-command keeps `asked`, unless it was waiting for permission.
- Collisions, only between Sessions that have not ended:
  - `same_file`: both edited the file (`Edit`, `MultiEdit`, `Write`, `NotebookEdit`) and `git log -1 --format=%ct -- <path>` shows no commit as new as the earlier of their latest edits. Outside git, or without an answer in 2 s, there is none. Listed on both.
  - `same_checkout`: one ran a destructive git command that changes a working tree the other had worked in by then. A linked worktree is its own tree. Listed on both.
- The ID is made of the Session and where the log line starts (plus the other Session for a collision).
- Not seen: edits made by shell commands, git aliases, and what scripts do.

## Inbox file

`inbox.json` in local app data, shared by all Workspaces (`kiln_core::inbox`):

```json
{"v": 1,
 "entries": [{"id": "message:1798500000000000000", "kind": "error", "text": "Could not save settings", "at": 1798500000}],
 "seen": [{"id": "01a2b3c4:120", "at": 1798500000}]}
```

- `entries`: what is unseen, oldest first. `kind` is `warning`, `error` or `limit`. A warning has its ID from "Warnings", its `session`, the `words` of its part of the command (what `hidden_warnings` patterns match; for a command hidden only as a whole, `""` and the whole command; absent for two Sessions on one file) and, when it restates a destructive command in a shared checkout, `base`, the ID it replaces. An error or limit has a `message:` ID, and the same text while unseen keeps one entry with the newest time. `at` is in Unix seconds.
- `seen`: warnings already seen or hidden, so that reading an event log again does not bring one back. `at` of a `seen` entry is the newest time its warning was met. Warnings from more than an hour before the app started are not taken in, and older `seen` entries are dropped on load.
- An item this build cannot read, such as one of an unknown `kind`, is left out and the rest is kept.
- A missing or unreadable file reads as empty. A file of a newer version reads as empty and is not overwritten.

## Session card

What the live card of a Session says. Derived from the event log (the same read as "Proof of checks") and from the transcript the log names, never stored, and without a model call. Each part is left out when it is not known.

- `asked`: the last main-agent `UserPromptSubmit`, at most 400 characters. A prompt that is one `<name>…</name>` block is Claude Code's own and is skipped.
- `why`: the last three text blocks Claude wrote since that prompt, from the transcript, at most 600 characters each, cut at a word with `…`. No thinking, tool calls or sub-agent lines. The transcript is read by offset, whole lines only, the first time from its last 1 MiB.
- `doing`: the main agent's latest open call (its `description`, else tool and target) and the number of open calls in sub-agents.
- `plan`: the main agent's `TodoWrite` `todos` (`content`, `status`), or `TaskCreate` (`tool_input.subject`, `tool_response.task.id`) and `TaskUpdate` (`taskId`, `status`, `subject`; `deleted` removes). States `pending`, `in_progress`, `done` (`completed`).
- `permission`: tool and whole command or path of the last `PermissionRequest`, never shortened, until a later event of that agent (`Notification` does not count, except `idle_prompt`), a new prompt or the end.
- `finished`: `last_assistant_message` of the main agent's `Stop`. It takes the place of `why` and `doing` until the next prompt.
- `changed`: files with added and removed lines from the Session's git snapshots, and the other live Sessions that edited them. Read only for a card on screen: at most every 5 s while running, once after the end.
- `checks` (the latest of each kind) and `warnings`, as above.
- `state`: `starting`, `working`, `waiting` (a permission is shown), `idle` (the turn is over) or `ended`; start, end, Ticket, and `resumed_from`.
- `clock`: `phase` (`working` since the last prompt or the end of the last wait when later, `waiting` since the permission or question, `done` since the turn ended: `Stop`, an interrupt, or the `idle_prompt` reminder; an ended Session is always `done`) and `since`, from the event log. Left out without a prompt of the user's, and after `/clear` until the next one. The text, such as "working 12 min" or "done 2 h ago", is what `kiln session card` prints; it is never stored.
- `context_percentage`: how full the context window is, as the statusline input of Claude Code reports it (`context_window.used_percentage`). Left out when not reported, and after `/clear` until the next prompt; never estimated from tokens.
- Without a prompt of the user's there is no `why`. A main-agent call that was interrupted ends the turn. `/clear` and `/resume` drop `asked`, `why`, `plan` and `finished`.

## Script candidates

Derived from event logs and never stored (`kiln_core::scripts`). Only main-agent `PostToolUse` lines count (a call that failed or was denied has none). A prompt, or a tool other than `Bash`, `PowerShell`, `Read`, `Glob`, `Grep` or `TodoWrite`, ends a run.

| Kind | Rule |
| --- | --- |
| `repeated` | A command, or a run of up to 4 consecutive commands, run 3 times in one Session or in 2 Sessions. Everyday commands (listing, reading, searching, `git status`/`diff`/`add`/`commit`/`push` and the like) are left out of runs; a single command also needs 2 working parts, 4 words or 40 characters. A run only ever seen inside a longer one is dropped. |
| `long` | One command of 4 or more chained or piped parts, or 200 or more characters, without a heredoc, that is not already `repeated`. |
| `lookup` | A run of searches and reads with at least 5 distinct steps, 2 of them searches. The same set of steps is the same candidate. |

When a sync sees a Session end (within 24 hours), candidates it took part in become Script cards (see "Script cards"); those that look secret, hold control or invisible characters (other than newline and tab) or exceed 8 KiB do not. A candidate's `key` is a hash of its kind and steps. A step is referred to by Session and by its index among the log's valid records. Previews are the command, pattern or path on one line cut to 80 characters, and are withheld for text that looks like it holds a credential (a heuristic).

## Cards

Local app data, never part of a Workspace: `<local app data>/cards.jsonl` (`KILN_DATA_DIR` overrides the data folder), shared by all Workspaces (each card names its own). Append-only JSON lines, UTF-8, `\n`-terminated; every record has `"v":1`, `"ts"` (RFC 3339 UTC, milliseconds) and `"type"`. Readers skip and count lines that are not valid records or carry another `v`, ignore an unfinished last line, and ignore a resolution of an unknown card; the first resolution of a card wins.

```json
{"v":1,"ts":"2026-12-21T10:00:00.000Z","type":"card_created","card":{"id":"01a297f1437c943970f2","kind":"decision","title":"Is Session 01a297f1437c now working on kiln-2?","body_md":"...","options":[{"key":"rebind","label":"Switch to kiln-2"},{"key":"keep","label":"..."}],"session":"01a2...","ticket":"kiln-1","workspace":"/canonical/workspace","meta":{"type":"drift","from":{"kind":"ticket","id":"kiln-1"},"other":{"kind":"ticket","id":"kiln-2"},"source":"prompt","hint":"first line of the prompt"},"created":"2026-12-21T10:00:00.000Z"}}
{"v":1,"ts":"2026-12-21T10:05:00.000Z","type":"card_resolved","id":"01a297f1437c943970f2","option":"rebind"}
```

- `kind`: `decision` (needs a call) or `info`. `session` and `ticket` may be `null`. `meta` is opaque to the store (`null` when unused).
- `label` (optional): `decision`, `pr`, `finding`, `script`, `skill`, `hook` or `result`, shown as the card's tag. A card without it gets one from what it is: `meta.type` `review_finding` is `finding`, `script` is `script`, `pull_request` is `pr`, any other Info card `result`, any other Decision card `decision`. An unknown value reads as `decision`.
- `{"type":"card_updated","id":"...","title":"...","meta":{...}}` replaces the title and `meta` of an open card; on a resolved card only a `meta` with `"undone":true` applies. An older Kiln skips it.
- Pull request cards are Decision cards with `label` `pr`, options `merge`, `discard` and `chat`, and `meta` `{"type":"pull_request","repo":"owner/name","number":7,"base":"main","head":"<commit>","added":10,"removed":2,"files":3,"checks":{"passed":2,"failed":0,"pending":0}}`, plus `"unmergeable":true` when GitHub says it cannot be merged, `before` and `after` (picture paths, never contents) and `note` (why the last button did not finish). `answer` is the sentence saying what changed. `merge` and `discard` run `gh`; the card is resolved only once the pull request is merged (`option` `merge`, `text` `merged`) or closed (`discard`, `closed`), also when that happened elsewhere. `chat` writes nothing.
- Drift cards (`meta.type` `drift`) offer `rebind` (append `session_rebound` to the Session's log with the other ticket), `keep` (no log line; no further drift cards for that ticket in that Session) and `discovered` (create a Ticket whose title is the first line of the prompt, at most 80 characters, with `discovered_from` the bound Ticket when it is a Workspace Ticket, then `session_rebound` to it). `meta.source` is `prompt`, `branch` or `command`; `hint` is the prompt's first line, the branch or the command. The side effect runs first and the `card_resolved` line is written after it, so a crash in between leaves the card open.

- Agent Decision cards (`meta` `{"type":"agent_decision"}`, raised by `kiln decide`, ADR-0014) add optional keys, still `"v":1`; lines without them read as before and older Kiln ignores them. `title` is the question, `body_md` is empty (agent text is plain text, never Markdown) and `session` and `ticket` are the Session's. The card may carry `answer` (string), `urgent` (bool) and `evidence` (`{"files":[{"path":"/abs/a.rs","line":7}],"diff":true,"image":"/abs/p.png","mock":{"path":"/abs/m.html","title":"New panel"}}`; `mock` is left out when there is none; absolute paths, never contents). An option may carry `gives`, `gets`, `effect` (strings) and `recommended` (bool). Option keys are `1` to `3`.
- An agent Decision card is answered with one of its option keys, `other` (needs `text`) or `decline`. `card_resolved` then may carry `text` (the user's note or own answer, at most 1,000 characters). `{"type":"card_put_aside","id":"...","on":true}` (`false` takes it back) keeps a card open but marked for later; the last record wins. An older Kiln skips it.
- A card raised with `--replaces` takes the old card's `created`, and the old card gets a `card_resolved` with `option` `replaced`.
- `<local app data>/cards.lock` is an empty lock file that keeps concurrent `kiln decide` calls within the limits.
- An open card passes when its `meta.type` is `agent_decision` or `drift`, its Session is one of this Workspace's, and either its Ticket is `done` or its Session has ended and cannot be restored (a Claude tab in `restore.json` or `restore-last.json` that can still come back). Put-aside cards pass too. A card a Ghost run waits on stays open, and so do the other questions of that Session or for that Ticket. The same holds for the questions of the Session of a step that the saved run still has as `running`, until its end is recorded or the director finds it lost. A passed card gives a Ghost no answer. The sync writes `{"v":1,"ts":"...","type":"card_resolved","id":"...","option":"passed","text":"<the card's answer>","reason":"session_ended"}` (`ticket_closed` when the Ticket is done; `text` is left out without an answer). `reason` is read into `meta.passed_reason`. An older Kiln shows the card as resolved. A passed drift card is not raised again.
- `{"type":"card_answered_from","id":"...","phone":"Pixel"}`, written after `card_resolved`, says the card was answered from a paired phone; it is read into `meta.answered_from`. An older Kiln skips it.

- Ghost approval cards (`meta.type` `agent_ready`, with `created`, `repo` and `path` as in `agent_ready` of the Ticket prefs file) are Decision cards titled `Let a Ghost work on <ID>?`, raised when a Session asks for the label `agent-ready`, at most one open per Ticket. The text names the repository and folder. A request made after either changed closes the open card with `no` and raises a new one. Options: `yes` adds the label and records the user's approval, and is refused when the Ticket's repository or folder differs from the card's; `no` does neither. `kiln` with `KILN_SESSION` set cannot answer `yes`; an answer in the app always counts as the user's.

### Result records

A card may carry `result` (ADR-0027), in `card_created` as a key of `card`, or set by its own line. Still `"v":1`. An older Kiln skips the line and shows the card's title and `body_md`.

```json
{"v":1,"ts":"2026-12-25T10:00:00.000Z","type":"card_result","id":"01a2","title":"...","body_md":"...","ticket":"kiln-7","meta":{},"result":{"content":{"headline":"Result cards join per Ticket","outcome":"done","added":["kiln result"],"numbers":[{"label":"Cold start","before":"900 ms","after":"420 ms"}],"pictures":[{"file":"01a2/1.png","caption":"Card"},{"before":"01a2/2.png","after":"01a2/3.png","caption":"Bar"}]},"parts":[{"ticket":"kiln-7.1","state":"open","content":{"headline":"Record stored","outcome":"partial"},"facts":{}}],"facts":{"tickets":["kiln-7"],"sessions":["01a297f1437c943970f2"],"cost_micros":3000000,"prices":"2026-12-24","tokens":1100000,"secs":720,"files":[3,40,5],"checks":[2,1]},"tree":{"total":12,"finished":5,"failed":0,"ended":false,"stopped":false}}}
```

- `card_result` replaces `title`, `body_md`, `ticket`, `meta`, `result` and `options` of an open card; on a resolved or unknown card it changes nothing. `ticket` and `result` may be `null`. A line without `options` (older builds) keeps the card's.
- A Ghost's `kiln result` writes no card but `{"v":1,"ts":"...","type":"ghost_result","workspace":"...","ticket":"kiln-7","session":"...","content":{...}}`. A later line of a Session replaces what that Session handed in before; the Sessions of one Ticket are then merged, in the order of their latest lines. An older Kiln skips it.
- The Ghosts of one allowed tree (or of one lone Ticket) fill one card with `meta.ghost_root`. An open card with `result.tree` counts in the inbox and shows on the phone once `failed` is above 0, `ended` or `stopped` is true, or `meta.counted` is set; `counted` is set the first time and stays. A card without `tree` counts while open.
- With `tree_pages` on, an open result card whose tree has `ended` or `stopped` gets one page in `.kiln/pages/` and then `meta.page` `true`; a deleted page is not written again.
- `content`: `headline`, `outcome` (`done`, `partial` or `failed`), and the lists `added`, `removed`, `changed`, `numbers` (`label`, optional `before`, `after`), `notes` and `pictures`. A picture is `file` or `before` and `after`, each with `caption` (may be empty).
- `parts`: `ticket` and/or `label`, `state` (`failed`, `open` or `done`), `content` and `facts`.
- `facts`: `tickets`, `sessions`, `cost_micros`, `prices` (date of the price list), `shared`, `tokens`, `secs`, `files` (files changed, lines added, lines removed) and `checks` (passed, failed).
- `tree`: `total`, `finished`, `failed`, `ended`, `stopped`.
- Empty lists, missing values and an absent `tree` are left out; `shared` is written only when `true`.
- Pictures are copies in `<Workspace>/.kiln/cards/<card id>/<n>.png` or `.jpg` (by content), numbered upwards and never overwritten. `file`, `before` and `after` are relative to `<Workspace>/.kiln/cards/`.
- `body_md` of a result card is the headline, then each non-empty list under `Added`, `Removed`, `Changed`, `Numbers`, `Notes` and `Parts` as `- ` lines. A number with a `before` reads `before → after`; a part reads `<ticket>: <headline>`, with its label when it has no ticket.

### Session result cards

An Info card with `meta.type` `session_result`. It is made by `kiln result` (always), or by a sync (app or CLI) for a Session of the Workspace that has ended, ran at least one agent event, ended less than 24 hours ago, is named by no open result card, has a Ticket or changed files, and has result cards on: the Setting `result_cards` is on and the Ticket or External ticket has not turned them off in `ticket_prefs.json`. A Session whose card was resolved before its last prompt may get a new one. Sub-agents never get cards: only main-agent events count. Reading, raising and resolving these cards happens under the lock `cards.lock`.

- Place: the card's `ticket` is the lowest Ticket that contains all the Tickets of a hand-in and its parts (else the Session's Ticket). Unrelated top-level Tickets get one card each; a part without a Ticket goes on the first. A Ticket that no longer resolves falls back to the Session's Ticket, else none.
- Join: work for a Ticket joins its open result card of the same Workspace without `tree` or `meta.ghost_root`; Scratch joins only its own Session's card. A hand-in replaces the content when its Session is the only one on the card, else it merges: newer headline and outcome, lists newest first within their limits, newer numbers and pictures when there are any, parts replaced by ticket or label. A sync never changes the headline, outcome or body of a handed-in card. A card a Session made without a Ticket moves to the Ticket of that Session's next hand-in; when that Ticket already has an open card, the hand-in joins that one and the card without a Ticket stays as it is.
- A card holds at most 20 parts. A further one takes the place of the oldest, so the other parts keep their places, and `meta.parts_next` is the place the next one takes (absent: 0). A joined card may hold more than 12 picture files and 20 MB: those limits are for one hand-in.
- `title`: the headline of a hand-in; of a sync's card `Session <12-digit short ID> finished: <Ticket or External ID | Scratch>`. `session` is the first Session.
- `body_md`: of a sync's card the Session's final assistant message, at most 20,000 characters (a longer text is cut and ends with `[N more characters not shown]`); with no message, `The agent left no final message.`. Its headline is the first non-empty line, at most 80 characters, else `Session finished`. Nothing else is summarised: the card does no LLM work.
- `options`: `attach` (append to the Working Doc, see Working Doc; only when there is text and the Session is not Scratch) and `dismiss` (label `Got it`).
- `meta`: `type`, `binding`, `handed` (a hand-in is on the card), `has_text`, `settled` (Sessions whose figures are added), `shared_sessions` (Sessions whose cost is counted on another card), `settled_at` (per settled Session, the time of its last event then), `text_session` (the Session whose text the card holds, and whose result `attach` appends; absent on older cards: the last Session), `parts_next`, and on a sync's card `facts`, `source`, `truncated`, `ended` and `exit_code`, for example `{"type":"session_result","binding":{...},"facts":"Duration 5m 03s, 3 files changed (+40 -5), exit 0","has_text":true,"source":"stop_payload","truncated":false,"ended":"<RFC 3339>","exit_code":0,"handed":false,"settled":["01a297f1437c943970f2"]}`.
- Figures (`result.facts`) come from Kiln's records when a Session ends and add up over its Sessions; a missing one is left out. `cost_micros` needs a list price for every model. `checks` is (passed, failed) over the newest finished run of each kind and scope of the last Session. A shared Session adds no cost or tokens, and `shared` marks a card that has no cost for that reason. When the card that would count it was dismissed before the Session ended, an open card sharing it counts it instead. A settled Session with a later `Stop` updates its open card: the figures of the card's Sessions are added up again (kept as they are when one of them is gone from the index), and a card without a hand-in takes the new text. While a Session of the card has not ended, the card is left as it is and `settled_at` does not move; it is updated once none is running. Attaching one Session (`kiln session attach`, the diff panel) resolves its open card only when no other Session is on it.
- A card without pictures takes the before and after page pictures of the Session's browser, at most 6 pairs and 20 MB.

The final message is the `last_assistant_message` of the last main-agent `Stop` payload in the Session's event log when it has one. Otherwise the transcript is read: `transcript_path` of the last main-agent `Stop` or `SessionEnd` payload, a Claude Code JSONL file of which only the last 1 MiB is read. The last `assistant` line (not `isSidechain`) with `text` parts gives the message (its text parts joined by a blank line; thinking and tool calls are ignored). Lines that do not parse, including a partly written first or last line, are skipped. `attach` reads the whole message again from the log (the card keeps at most 20,000 characters), falling back to the card's text.

The facts line is `Duration <42s | 5m 03s | 1h 02m>`, then `N file(s) changed (+added -removed)` from the start and end snapshots, `no code changes` when that diff is empty (normal) or `changes unknown (no snapshots)` outside git, then `exit <code>` (the terminal's exit code) or `ended (<reason>)`.

### Script cards

A Decision card with `meta.type` `script`, at most 3 open per Workspace, with options `save` and `dismiss`. It holds no command text: `meta` is `{"type":"script","key":"repeated-<16 hex>","kind":"repeated|long|lookup","name":"cargo-test","session":"<id>","records":[12,14],"digest":"<SHA-256 of the steps' tools and text>","steps":["<16 hex per step>"]}`. The text is read from the Session's event log (CRLF as LF) and must match `digest`, both to show it and to save it. A candidate whose steps are all covered by one earlier Script card of the Workspace (open, saved or dismissed), or whose `key` a file in `scripts/` already has, raises no card.

A Script an agent proposed (`kiln propose script`) is a Script card with `meta` `{"type":"script","key":"proposed-<16 hex>","kind":"proposed","name":"run-all","tool":"Bash|PowerShell","draft":"/abs/run-all.sh","sha256":"<of the file>","steps":["<16 hex>"],"evidence":[<sighting>]}`. Its text is the draft file, which must still match `sha256`.

### Proposal cards

Skill and hook proposals (ADR-0022) are Decision cards with `label` `skill` or `hook`, options `save_project` (only inside a repository), `save_all` and `dismiss`, `answer` the sentence saying what saving would spare, `body_md` Kiln's own words on when it is used, and `meta` `{"type":"proposal","what":"skill|hook","key":"skill:<name>|hook:<16 hex>","name":"...","draft":"/abs/file","sha256":"<of the file>","repo":"/abs/repo|null","evidence":[<sighting>]}`, plus `event`, `matcher` and `command` for a hook. A `<sighting>` is `{"session":"<id>","why":"...","ts":"<RFC 3339>"}`. A card whose draft no longer matches is resolved `replaced` when the proposal comes again.

Saving writes `meta.saved` (a `card_updated` line before `card_resolved`): `{"to":"project|all","name":"...","created":[{"path":"...","sha256":"..."}],"settings":null|{"path":"...","sha256":"<after>","backup":"...|null","backup_sha256":"...|null"}}`. Taking it back needs every listed file unchanged, and sets `meta.undone` to `true`.

- `project` is `<repository>/.claude/`, `all` the first account's config folder (`CLAUDE_CONFIG_DIR` unless Kiln made it, else `~/.claude`). A Skill goes to `skills/<name>/SKILL.md`, a hook's script to `hooks/<name>`, its entry to `settings.json`.
- `settings.json` gains one entry under `hooks.<event>`; no other byte changes. The old file is kept beside it as `settings.json.kiln-backup-<card id>`. A file that is not strict JSON stops the save.

### Script file

`<Workspace>/scripts/<name>.md` (ADR-0009), written only when a Script card is saved, never over an existing file. `<name>` uses `a-z`, `0-9`, `-`; a taken name gets `-2`, `-3`, ...

````markdown
---
description: "cargo-test: repeated, 1 step"
machine: "workstation"
os: "windows"
kind: repeated
key: repeated-0123456789abcdef
created: 2026-12-21T10:00:00.000Z
---

# cargo-test

Saved by Kiln from a command path seen in Sessions, ...

## Step 1 (Bash)

```bash
cargo test --workspace
```
````

The block's fence is longer than any run of backticks in the step. The file is the user's to edit; Kiln reads `description` and `machine` (one line each) for the Primer and the skill, and `key` to avoid asking again.

### Generated skill

`<Workspace>/.claude/skills/kiln-scripts/SKILL.md`: frontmatter `name: kiln-scripts` and `description`, one `- <name>: <description> (machine: <tag>)` line per `scripts/*.md` (at most 200; no command text), and a last line `<!-- kiln:generated sha256=<hex of all before it> -->`. Kiln rewrites it after a save and at Session start, only while that hash still matches (line ends aside). With no Scripts it is not created.

### Removed card types

Cards with `meta.type` `"shared_checkout"` (two Sessions in one checkout, removed by [ADR-0010](adr/0010-sessions-are-numbered-terminals.md)) may be in `cards.jsonl`; readers ignore them.

- Ghost permission cards (`meta.type` `ghost_permission`, with `asked` (what auto mode refused), `allow` (permission rules) and `conversation`) are urgent Decision cards with options `yes` and `no`. `yes` allows the exact rules for the next step only and is refused where `KILN_SESSION` is set. Ghost stuck cards (`meta.type` `ghost_stuck`, with `conversation`) are urgent, with the same options: a step failed, ran out of time or rounds, ended not done, auto mode was not there, or the user's `settings.json` could not be read. Ghost stopped cards (`meta.type` `ghost-stopped`) are urgent, with the same options: a stopped sub-Ticket holds the pull request of a shared branch; `yes` lets it go on, `no` opens the pull request without it.

## Reviews

Local app data. Manual runs only (`kiln review`, or Review in the diff sidebar).

### Reviewer commands

Settings `reviewer_command` is a command template, split into words first and then filled in, so a path with spaces stays one argument; no shell is involved. Placeholders: `{prompt_file}`, `{schema_file}`, `{output_file}`, `{cwd}`, `{prompt_dir}`. The prompt is also piped to the reviewer's stdin. Defaults (from each CLI's documentation; change them in Settings if a flag turns out wrong):

- Codex: `codex exec --sandbox read-only --skip-git-repo-check --ephemeral --color never --json --output-schema "{schema_file}" --output-last-message "{output_file}" -C "{cwd}" -`
- Copilot: `copilot -p "Read the file {prompt_file} and follow the instructions in it exactly. Reply with only the JSON object it asks for." -s --no-ask-user --no-color --stream=off --add-dir "{prompt_dir}" --allow-tool=read --deny-tool=write --deny-tool=shell --deny-tool=url --deny-tool=memory`

### Findings schema v1

The reviewer returns one JSON object: `{"version":1,"summary":"...","findings":[{"id":"f1","severity":"high|medium|low","file":"path","line":12|null,"title":"...","detail":"...","suggestion":"..."|null}]}`. At most 10 findings are kept; titles are cut to 100 characters. The JSON is taken from `output_file`, else the reviewer's stdout (a code fence or surrounding prose is tolerated). Unreadable or invalid output gives an Info card "Review produced no valid findings" with the end of the raw output; it is never read as "no findings".

### Review log

`<local app data>/reviews.jsonl`, append-only JSON lines (`"v":1`, `"ts"`, `"type"`), same reading rules as the card log. `review_started` carries `id, reviewer, prompt_version, scope (session|ticket), ticket, session, workspace, repo, from, to, files, omitted, pid, terminal, dir` (a diff sidebar review has scope `session`, and `session` may be `null`); `review_finished` carries `id, status (ok|invalid|failed|timeout), exit, findings, cards, source, summary, error`. Closing a review's terminal cancels it: the run ends `failed` with error "cancelled: ...", and the reviewer's whole process tree is killed (the runner records the reviewer's PID in `reviewer.pid`; the reviewing process kills that tree, process group on Unix, `taskkill /T` on Windows). Each run's prompt, schema, `job.json`, `reviewer.pid`, raw output and `result.json` are in `<local app data>/reviews/<id>/`.

Finding cards are Decision cards titled `Fix this <severity> finding in <file>?` with the finding's title as `answer`, its file as evidence and the options `accept` (recommended) and `dismiss`, with `meta.type` `review_finding` (`review, repo, finding, severity, file, line, title, detail, suggestion, reviewer`). Zero findings, invalid output and failed runs give one Info card (`meta.type` `review_info`).

**When a finding counts as new.** A review skips a finding that matches a card already in the card log by Ticket (for a review with no Ticket: by Session; with no Session either: by `repo`), file and title (case-insensitive). A match is an open finding card, or one the user dismissed, unless the new finding is more severe (`high` > `medium` > `low`) than the dismissed one. That keeps dismissed findings gone while a worse reading of the same problem still shows. An accepted finding is not suppressed: it went to the agent, and a later review that still finds it should say so. The same finding in another Ticket, file or (with a changed title) wording is new; there is no expiry.

### Deliveries

`<local app data>/deliveries.jsonl`, append-only JSON lines (`"v":1`, `"ts"`, `"type"`), same reading rules as the card log (bad lines, other versions and an unfinished last line are skipped; the first record of a kind for an ID wins). The ID is the finding or Decision card's ID, so a card is delivered at most once. The file is not pruned.

```json
{"v":1,"ts":"2026-12-21T10:00:00.000Z","type":"queued","id":"<card id>","workspace":"/canonical/workspace","session":"<id>|null","ticket":"kiln-3|null","title":"[high] ...","text":"[high] src/a.rs:7 - Title\ndetail\nSuggestion: ..."}
{"v":1,"ts":"...","type":"delivered","id":"<card id>","terminal":3}
{"v":1,"ts":"...","type":"cancelled","id":"<card id>"}
```

Answering an agent Decision card queues the same way, with `"kind":"answer"` added and `text` one of `Answer to your question "<question>": <label>. <effect> Note: <note>`, `...: none of the options: <text>` or `...: declined; do not do any of the options` (cleaned like finding text). A different answer to a card whose answer is already queued is refused. In one paste the answers come first, then the findings under their own heading.

Accepting a finding card (`cards resolve <card> accept`, or Accept in the popover) writes `queued` first and then resolves the card; queuing a card twice is a no-op. `text` is the finding made safe for a terminal: escape sequences (CSI, OSC and other strings, two-character escapes), control characters, invisible and bidi characters removed (tab becomes a space), blank-line runs collapsed, each of title, detail and suggestion and the whole finding capped (1,500 characters). Dismissing queues nothing.

The running Kiln app delivers pending items (it is the only process that owns terminals; the CLI only queues and lists). Target: the card's Session, else (a Ticket-wide review) the Ticket's newest Session that has not ended. All pending items for a Session go out as one paste (at most about 6,000 characters; the rest follows), as `Code review finding(s) for your changes. ...` with numbered findings, written in one write as a bracketed paste (`ESC[200~ ... ESC[201~`) when the terminal enabled that mode, else flattened to one line, followed by Enter. `delivered` is written right after the write (at most once; a crash in between can lose, never repeat, a delivery). Whether to write is decided from the Session record and its hook events (`attention`), checked on every poll (2 s):

Checked in this order; the first that applies wins:

| State | Result |
| --- | --- |
| Session ended, terminal closed or gone, terminal not the Session's agent (no `KILN_SESSION` match, or a shell), Session started by another Kiln process, no such Session | never written; stays pending with the reason |
| `starting` (no hook event yet) | waits |
| permission prompt open (`Notification` of that type, not cleared by a later tool/stop event), or the agent asked a question (input wait while a turn is running) | never written, not even by Send now; pending until it clears |
| a main-agent tool call with a `PreToolUse` and no `PostToolUse` yet (`open_tools`; the permission notification can arrive after the prompt is on screen) | never written, not even by Send now. Parallel calls are tracked one by one. Cleared by the call's `PostToolUse`, `PostToolUseFailure`, a `Stop`, a `UserPromptSubmit`, `SessionStart` (not `compact`)/`SessionEnd`, or an `idle_prompt` notification, so a denied, failed or interrupted call cannot block forever. A tool that simply runs long is indistinguishable and also waits |
| text written within 10 s and no event since | waits |
| mid-turn (a turn started and no `Stop`) | waits for idle; Send now writes anyway |
| draft: the user typed or pasted text after the last `UserPromptSubmit` (or typed and the agent never got a prompt) | waits ("you have unsent text in the terminal"); the button "Send after my text" writes anyway, after the user's text. The rule is `deliver::has_draft`: only keys that can put text in the input box count (printable characters and pastes; not Enter, Tab, Esc, arrows, Backspace, Ctrl/Alt combinations, mouse, focus or wheel reports, terminal replies or Kiln's own writes), kept with their time by the terminal service (`TerminalHandle::text_inputs`, not persisted). Text typed during a tool call that showed a permission prompt or question (its `answer_windows` span, from the call's `PreToolUse` to its `PostToolUse`, `Stop` or next prompt) is an answer, not a draft, when it totals at most one character (`1`, `y`); fast answers given before the notification arrived fall inside the span. Anything else after the last prompt is a draft. Known misjudgements: a one-character draft typed while a prompt is open counts as an answer (text is sent over it); a longer typed answer (feedback for a rejected call) counts as a draft and holds until the next prompt (Send after my text overrides); an erased draft, an open menu that took no typing, and slash commands that fire no prompt event keep counting as a draft until the next prompt |
| last event younger than 1 s | waits |
| idle (also an idle prompt) | written |

Pending items show on their card ("Not sent yet: <reason>", with Send now (or Send after my text) when only a busy agent or your draft is in the way, and Cancel send); `kiln cards deliveries` lists them. Detection is best effort: it relies on the agent's hook events, which can lag by a moment, and it only sees that the user typed, not what is on their screen (a menu that took no typing is invisible).

## Layout files (removed)

Saved layouts (`<local app data>/layouts/<name>.json`) are gone ([ADR-0010](adr/0010-sessions-are-numbered-terminals.md)). Kiln neither reads nor writes them; old files may be deleted. Open document and diff tabs are in `ui.json`.

## Todo list

`<workspace>/todo.md` ([ADR-0012](adr/0012-todo-list.md)): the user's own quick list, separate from Tickets. A markdown task list; the order of the lines is the priority.

```markdown
# Todo

## High

- [ ] Renew the certificate
  Indented lines belong to the item above and move with it.

## Medium

- [ ] Back off between attempts

## Low

## Done

- [x] Write the release notes
```

- An item is a line `- [ ] text` or `- [x] text` (also `*` or `+`) with no indent and some text, under `## High`, `## Medium`, `## Low` or `## Done` (any case), or above the first `## ` heading (read as Medium). Indented lines right below it belong to it.
- `## Normal` is the old name of `## Medium` and is read as the same priority, never rewritten (ADR-0013). A file with both is read as Medium in file order; new items go under the first. A new file or one without the middle heading gets `## Medium`.
- Ticking moves the item to the top of `## Done` as `- [x]`; unticking it there moves it to the end of `## Medium`. An item ticked by hand inside a priority section counts as done and stays there; a `[ ]` line under `## Done` counts as open, Medium.
- Every other line (frontmatter, notes, other headings and everything under them, code fences) is kept as it is. A missing section is added in its place when first needed; an empty file or none gets all four.
- Items have no ID. An edit names one by its text, whether it is ticked and which of several equal ones it is, and is applied to the file as it is at that moment, so lines another program added or moved stay. When the item is gone, nothing is written.
- Writes hold the Workspace lock, keep the BOM and line endings, replace the file atomically (temp file and rename) and are retried when another program wrote meanwhile. Files over 2 MiB, binary or not UTF-8 are not read.
- The app looks for outside changes every second while the Todo panel is open (every 3 s while closed).

## Ghost worktrees

Worktrees Kiln makes are in `<local app data>/worktrees/<repo>/<ticket>`, on branch `ghost/<ticket>-<short title>`. When another Workspace holds that folder or branch, both end in `-<workspace>`, the first 8 hex digits of the Workspace's hash, and the Workspace goes on using the suffixed folder. A Workspace holds them while one of its runs works in them, while the listed worktree's `workspace` (the Workspace's hash; absent in entries an older Kiln wrote, until a Ghost uses the worktree again) names it, and, after the worktree is gone, while the branch exists and its run of that Ticket and repository used the folder without the suffix. `<local app data>/worktrees.json` lists them; only a listed one is ever removed. An entry is written before git runs and taken back if git leaves no folder. It has `"unfinished": true` until `git worktree add` ends by itself; after a kill or a timeout the folder may be partial and is not handed out again until it is deleted.

```json
{
  "v": 1,
  "worktrees": [
    { "repo": "/work/repo", "path": "/data/worktrees/repo/kiln-4", "branch": "ghost/kiln-4-limit-sign-ins", "base": "main", "ticket": "kiln-4" }
  ]
}
```

Removing a worktree keeps `{"path": "...", "repo": "..."}` for it in an optional `removed` list beside `worktrees`, one entry per path, so that the savings report still counts what ran there for its repository.

A worktree stacked on another one's unmerged branch also has `start`, the commit where that chain of branches left what is merged: a Ghost's `.claude` files are compared against it instead of `base`. Once a branch below is merged it moves to the new base, or, when that base is itself an unmerged branch of Kiln's, to where that one's chain started. A file without it reads as before.

Unknown keys are kept. An unreadable file or another `v` is an error and the file is left as it is. `worktrees.lock` beside it is an empty lock file.

## Ghost step files

While a step runs, `<local app data>/agent/` holds `ghost-settings-<session>.json` (its `--settings`) and, when the repository names MCP servers, `ghost-mcp-<session>.json` (their definitions: the account's own for the repository, else the worktree's base commit's `.mcp.json`, else the account's own). On Unix only the user can read them (`0600`). Both are removed when the step ends, also on an error; the step holds a shared lock on each, and the next step removes any that nobody holds, left by a Kiln that died. A variable of the user's `env` that may be a secret (the login variables, a name with `KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `PASSWD`, `CREDENTIAL`, `HEADER` `AUTH` or `COOKIE`, ending in `_PAT`, `_PASS` or `_PWD`, or a URL with a login) is never in them: the process gets it in its environment ([ADR-0019](adr/0019-claude-accounts.md)). `<local app data>/ghost-rules.md` is the `ghost` skill's text, which each step appends to the system prompt.

No step runs, and a `ghost_stuck` card is raised, when the worktree's committed `.claude` settings, or the skills or commands of any `.claude` folder, define hooks, when an MCP server name is unknown, when the worktree's `.claude/settings.json`, `skills` or `commands`, or any `.claude` folder further down, differ from the base commit's on disk (line endings aside), in the index or in `HEAD`, or hold a link (on disk, folders named `node_modules`, `.venv`, `vendor` or `target` that git ignores are not looked into), when `.claude/settings.local.json` exists, or when an MCP server's definition would run something from the worktree (a relative command or script argument).

## Ghost director files

In local app data:

- `ghosts.json`: `{"v": 2, "runs": [{...}]}`, one object per run, naming its `workspace` and `ticket` (its next step, round, conversation, worktree, open cards, tokens by stage). Written atomically after every change; `v` 1 (`runs` is a map by Ticket ID) still loads; a file of another `v` is refused and left. For the pull request a run also keeps `reviewed` (the commit of the last clean review), `head` (the pushed one), `slug`, `number`, `target` (its base branch), `below` (the Ticket it is stacked on, until merged), `group` (parent of a shared branch), `with` (the Ticket whose pull request holds its commits), `pushed_at`, `asked_at`, `settled` and `pr_card`; all may be absent. `hook_change` (absent or `null`: none) is the hook and `.claude` settings files, relative to the worktree and joined by ", ", that differed from where the branch started after the last step. `problems` (absent means none) lists the problems the last step's report named. `workspace` is the canonical key of the run's Workspace: a director acts only on its own Workspace's runs and keeps the others as they are, also one of the same Ticket ID. A run without it (older files) counts as one of the reading Workspace, and takes that of the next director. `taken` (absent means `false`) is set by the director once a taken-over Ticket is held.
- `ghosts-taken.json`: `{"v": 1, "taken": {"<workspace key>": {"<ticket>": {"session": "<session id>", "released": false}}}}`, the Tickets the user has taken over and the Session each is taken over in (absent until one starts). `released` is a give-back no director has gone on from yet; the next one removes the entry. Written atomically under `ghosts-taken.lock`. A file of another `v` is refused and left.
- `output/ghost-ci/<ticket>-<workspace>-<n>.txt`: the whole log of a failing job that was shortened; `<workspace>` is the first 8 hex digits of the Workspace's hash. Files without it are from an older Kiln and are not touched.
- `ghosts.lock`: held by the one director.
- `ghosts-director.json`: `{"v": 1, "workspace": "<workspace key>"}`, the Workspace of the director that started last; it counts only while `ghosts.lock` is held. A file without `v` is from an older Kiln and reads the same.
- `ghosts-start.json`: an array of `{"v": 1, "workspace": "<workspace key>", "ticket": "<id>" or null}`, the starts `kiln ghost start` handed to a director (`null`: every stopped run). Written under `ghosts-stop.lock`. The director takes its Workspace's entries once a tick; a new director drops those left over. An entry without `v` is from an older Kiln and counts as 1; one of another `v` is not taken.
- `ghosts-stop.json`: an array of the stops the user asked for. An entry is a Ticket ID or `"*"` for all, in every Workspace, or `{"workspace": "<workspace key>", "ticket": "<id or *>"}` for one Workspace. An older Kiln reads a file with such a scoped entry as no stops.
- `ghosts.log`: JSONL of `{"ts", "ticket", "stage", "note"}`.

A Ghost's Session log also gets `{"type":"ghost_stage","stage":"implementing"}` from `kiln stage`.

## Ticket prefs file

`<local app data>/ticket_prefs.json` (`KILN_DATA_DIR` overrides the data folder): per-Ticket viewing preferences of this machine. They are not part of the Ticket and never touch its file. Written atomically (temp file and rename), keeping keys this build does not know.

```json
{
  "v": 1,
  "workspaces": {
    "9f3a1c0d5b7e2a64": {
      "kiln-3": { "result_cards": true },
      "ux-692": { "result_cards": true }
    }
  }
}
```

- `v`: format version, currently `1`. A missing, unreadable or other-version file counts as empty (every toggle off) and is replaced by the next write.
- `workspaces` is keyed by the 16-hex-digit hash of the canonical Workspace path (the name of its index file, `index/<hash>.sqlite`), then by the lower-cased Ticket or External ticket ID.
- `agent_ready` (absent or `null` by default): what the user allowed a Ghost to work on, as `{"created": "...", "repo": "web" | null, "path": "/work/web" | null}`: the Ticket's `created` timestamp, the `repo` that counted (its own or the nearest parent's) and the folder Settings gave that name (`null` when none or unknown). A Ticket's own yes counts only while it has the label `agent-ready` and all three still hold, so a later Ticket with the same ID, another repository and another folder all start unapproved; the body and other fields may change. Any other shape, such as the timestamp alone, counts as unapproved. Every write of the file holds the Workspace lock. Set by the switch in the Ticket detail, by `kiln create`/`kiln update` outside a Session and by the card's `yes`; removed with the label, or when Kiln sees the Ticket without it. It may also hold `covers`, `{"<ID>": "<created>"}` (absent when empty): Tickets below this one whose ID does not continue its ID, recorded when the yes was given or when the user moved them there. A Ticket below, with or without the label, is agent-ready when its ID continues this ID, or `covers` names it with the same `created`, or its ID continues that of a Ticket between them that `covers` names so, and it means the same `repo` and folder. An entry of `covers` is dropped once Kiln sees that its Ticket is no longer below this one (`kiln update --parent`, or the app reading a changed file). An older yes without `covers` counts for the IDs that continue it.
- `ghost_off` (absent or `false` by default): the user switched a Ticket below a yes off. While `true`, this Ticket and every Ticket below it (by `parent`, or by an ID that continues its ID) is not agent-ready, whatever yes it has or gets, and whatever `created` its file says. Switching off also removes this Ticket's own yes and takes it and the Tickets below it out of the `covers` of every yes above. Only the user's switch, the card's `yes` or `kiln create`/`kiln update` outside a Session on this Ticket clears it. A file without the key has no exceptions; a build that does not know it keeps it and ignores it.
- `ghost_left` and `ghost_held` (absent or `null` by default): the Ticket's `created` timestamp, counting only while the two match. `ghost_left`: Kiln saw this Ticket not below a Ticket that `covers` names and whose ID its own ID continues, so it is no longer covered through that ID. `ghost_held`: an agent's `kiln update --parent` moved this Ticket, or a Ticket above it, out from under a switched-off one, so no yes counts for it. Both are cleared for a Ticket and everything below it by the user's `kiln update --parent`, switch or card `yes` on it, and by a `kiln create` or `kiln update --add-label agent-ready` of it outside a Session. A build that does not know them keeps and ignores them.
- `result_cards` (default `true`): raise a session result Info card when a Session on this Ticket ends, unless the Setting `result_cards` is off. Changed in the Ticket detail ("Result cards") and by `kiln ticket prefs <ID> --result-cards on|off`. An External ticket is toggled by its ID (CLI); Scratch has no ID and follows the Setting.

## Instance file

One Kiln runs per data folder ([ADR-0016](adr/0016-closing-the-window-keeps-sessions.md)). It holds an exclusive lock on `<local app data>/instance.lock` (an empty file; the operating system releases the lock when the process ends, however it ends) and listens on `127.0.0.1`, on a port the system picks. `<local app data>/instance.json` says where:

```json
{ "version": 1, "pid": 4242, "port": 50213, "token": "9f2c0e…" }
```

`token` is 128 random bits as 32 hex digits, new at every start. The file is written atomically, readable by its user only (mode `0600` on Unix; on Windows it takes the access list of the user's local app data). It stays after Kiln ends and means nothing while the lock is free.

A second start that finds the lock held sends `show <token>\n` to the port and waits for `ok\n`, then exits 0; the first brings its window to the front. Any other line or a wrong token closes the connection. There is no other command. Without an answer within 5 s the second starts as if it were alone. Helper processes and smoke runs take no part.

## Phones file

`<local app data>/phones.json`: the phones paired with this Kiln ([ADR-0023](adr/0023-phone-access.md)). Written atomically (temp file, then rename), readable by its user only as the instance file is. No token is stored, only its hash. Times are Unix seconds; `last_seen` is written at most once a minute. `user` is the `Tailscale-User-Login` of the pairing request: shown in Settings, never used to allow anything. Unknown keys are kept. A missing file means no phones. A file that cannot be read, is damaged or has a newer `version` reads as none and is not overwritten. An entry of `phones` that cannot be read is skipped and written back as it was.

```json
{ "version": 1, "phones": [
  { "id": "5b0c9a7d2e41f6a3", "name": "Pixel", "token_hash": "9f86d081…", "paired_at": 1798100000, "last_seen": 1798103600, "user": "someone@example.com" }
] }
```

A phone that asked for notifications also has `push`: `{"endpoint": "https://...", "p256dh": "...", "auth": "..."}`, as its browser gave them (keys in base64url). It is removed when the push service answers `404` or `410`, and when another paired phone gives the same `endpoint`. An older Kiln keeps it as an unknown key.

`<local app data>/push.json`: the key pair by which push services know this Kiln, `{"version": 1, "key": "<the P-256 private key, base64url>"}`. Made at first use, written atomically, readable by its user only. A file that is damaged or has a newer `version` is not overwritten, and no phone is notified. Deleting it makes new keys; each phone's app then has to turn notifications on again.

A message is encrypted per RFC 8291 and signed per RFC 8292. Its plain text is `{"title": "TIX-4 has a decision for you", "anchor": "card-<id>", "open": ["card-<id>", "session-<id>", "ghost-<ticket>"]}`: `anchor` is what a press opens, `open` what still waits (at most 60), so that the phone takes back the rest. It is sent with `https` to a public address only, without a proxy or a redirect.

## Phone server

While `[phone] on` is set, Kiln serves HTTP on `127.0.0.1:<port>` only; `tailscale serve` adds HTTPS on the user's network. One request per connection; at most 8 connections, 64 KiB per request (head and body) 10 s for it to arrive and 3 s for its head. No `Transfer-Encoding`. No part of a request's path is used as a file name.

A request is taken only when `Host` is the host of the address `tailscale serve` has for Kiln's port, and `Origin`, which only a `GET` may leave out, is that address; anything else is `403`. So is everything while the address is unknown or `tailscale serve` does not lead to Kiln, while Funnel is on for any serve port that leads to Kiln's (proxy or TCP forward), and any request with a `Tailscale-Funnel-Request` header. Open without a token: `GET /pair`, `GET /pair.js`, `POST /pair` (`{"code": "...", "name": "..."}`, `application/json`) and the app's files that hold nothing of the user's, `GET /app.css`, `/sw.js`, `/manifest.webmanifest`, `/icon-256.png` and `/icon-512.png`. With a token `GET /` is the phone's app and `GET /app.js` its script; without one `GET /` is `401` with the pairing page. Answers carry a `Content-Security-Policy` that allows Kiln's own files only. Every other route answers `401` without the token of a paired phone, sent in the cookie `__Host-kiln` (`HttpOnly`, `Secure`, `SameSite=Strict`). A cookie is per host, not per port, so the browser sends it to every HTTPS port of the computer's name. A code has 8 characters, works once, lasts 5 minutes, ends after 10 wrong tries, and is kept in memory only.

With a token, a phone has these routes and no others. A `POST` body is a JSON object with `Content-Type: application/json`. A refusal is `{"error":"..."}`.

| Route | Body, or what it gives |
| --- | --- |
| `GET /api/state` | `cards`, `ghosts`, `sessions` (those that wait on a permission or a question; a decision is only its card), `todos` (open ones) and `usage` (a list of limits: the first account's, with `account` `null`, then each further account that has one, `account` being its name) |
| `GET /api/events` | Server-sent events, one per section of `state`, named after it: all at first, then each as it changes, and a `beat` after 15 s without one. At most 4 streams, 2 of them per phone; `503` for more. Token and Funnel are checked before each event |
| `GET /api/cards/<id>/picture/<image\|before\|after>` | The card's picture: PNG, JPEG, GIF or WebP, at most 4 MiB |
| `GET /api/cards/<id>/picture/r-<p>-<n>-<one\|before\|after>` | A result card's picture, at most 5 MiB: `p` is `0` for the card and `i+1` for `parts[i]` as recorded, `n` the picture's place there. Only a file the record names, inside `<Workspace>/.kiln/cards/` |
| `POST /api/cards/<id>/answer` | `{"option","text"?,"head"?,"base"?,"confirm"?}`. `head` and `base` are what a pull request card showed |
| `POST /api/cards/<id>/aside` | `{"on":true}` |
| `POST /api/ghosts/start` | `{"ticket":"..."}` |
| `POST /api/ghosts/stop` | `{"ticket":"..."}` |
| `POST /api/ghosts/allow` | `{"ticket":"..."}` of a run of the open Workspace, else `404`; gives `{"card":"<id>"}`, the card that asks to let a Ghost work on the Ticket (the open one when there is one); `409` while Tickets is off in Settings, with nothing written or logged |
| `POST /api/todos` | `{"text":"..."}`, added as Medium |
| `POST /api/todos/tick` | `{"text":"...","nth":0}`, as `todos` gave them |
| `GET /api/push` | `{"key"}`: the public key to subscribe with |
| `POST /api/push` | The browser's `PushSubscription` as JSON (`{"endpoint","keys":{"p256dh","auth"}}`); `400` when it is not an `https` address of the public internet |

A card has `result`, `null` or: `headline`, `outcome`, `boxes` (those to draw, in order: `pictures`, `changed`, `numbers`, `notes`, `parts`, `cost`, `checks`), `added`, `removed`, `changed`, `numbers` (`label`, `before`, `after`), `notes`, `pictures` (`caption` with `slot` and `number`, or with `before` and `after` slots and `numbers`, one for each; a number is the file's in its folder, so it changes when the picture is replaced, and the page adds it to the address as `?v=`), `ticket`, `message`, `quiet_facts`, `cost_lines` and `check_lines` (name and value), `tree` (`total`, `finished`, `failed`, `ended`, `stopped`, or `null`) and `parts` (`at`, its place in the record, which stays when the order changes, `ticket`, `label`, `state`, and `headline` to `pictures` as above; failed first, then open, then done). No path or file name of a picture is sent. `evidence.mock` is the mock-up's title or `null` and `evidence.diff` a flag: neither the mock-up nor the diff is sent, and no HTML or code of an agent is served to the page.

Text is sent with the folders of this computer and of network shares taken out. A folder Kiln knows leaves what is below it (the home folder reads `~`); any other absolute path (a drive, also written `/c/` or `/mnt/c/`, a `\\server\share`, or a Unix path under a usual top folder such as `/home`, `/Users`, `/tmp` or `/srv`) leaves its last name, and a bare home folder reads `~`. A command waiting for approval stays exactly as written, and so does a todo's text, by which it is ticked. A card's picture on a network share or device, or a link to one, is not read (`404`). `ghosts` holds the runs of the open Workspace only, and a stop of a Ticket with no run there is `404`. Each has `allowed`: whether its Ticket still has the user's yes (`false` when the Ticket file cannot be read). A start goes by the open Workspace's own Ticket: it is `404` when that Workspace has no Ticket of the ID, whatever another Workspace runs under it, and `409` when that Ticket is not allowed for Ghosts, also one with a run.

Merge, Discard, allowing a refused command and letting a Ghost work on a Ticket first give `{"confirm":"...","within":30}`; the same request with that `confirm`, from the same phone within 30 s, does it, once. An answered card gives `409` with `answered` `{"by","option","text"}`. A phone can save no Skill, hook or Script and has no way to a terminal, a prompt, files or settings.

`<local app data>/phone.jsonl` gets a line for each thing done from a phone: `{"v":1,"ts":"...","phone":"Pixel","what":"answer","target":"<card ID, Ticket or todo text>",...}`, with `option` and `session` for an answer and `on` for put aside. `what` is `answer`, `put aside`, `start ghost`, `stop ghost`, `ask to allow`, `add todo` or `tick todo`. A line has `"pending":true` when the phone got `202` because Kiln was still working on it.

## UI state file

`<local app data>/ui.json` (`KILN_DATA_DIR` overrides the data folder) remembers small UI state that is a convenience, never a source of truth: deleting it resets the UI to its defaults. Written atomically (temp file, then rename); keys this build does not know are kept when it rewrites the file.

```json
{
  "version": 6,
  "split_diff": false,
  "diff_wrap": false,
  "panel_widths": { "tickets": [300.0, 300.0], "diff": [480.0, 960.0], "todo": [320.0, 320.0], "ghosts": [320.0, 320.0], "plan": [320.0, 320.0], "settings": [300.0, 300.0] },
  "window": { "x": 410.0, "y": 140.0, "width": 1100.0, "height": 760.0, "maximized": false, "display": "1f0c…" },
  "sidebar": { "collapsed": false, "width": 300.0 },
  "diff_sidebar": { "collapsed": true, "width": 360.0 },
  "panel_order": ["todo", "ghosts", "tickets", "diff"],
  "tabs": [
    { "title": "kiln-7 doc", "doc": "/ws/tickets/kiln-7/doc.md" },
    { "title": "b.txt (a1b2c3)", "diff": { "session": "01a297f1437c943970f2", "file": "src/b.txt" } },
    { "title": "main.rs", "file": "/code/app/src/main.rs" }
  ]
}
```

- `version`: format version, currently `6` (7.2 added `diff_panel`, 14.1 `tabs`, 18.1 File tabs, 15.2 `window` and renamed `diff_panel` to `diff_sidebar`, version 6 added `panel_widths` and `diff_wrap`). Version `1` to `5` files are still read (missing entries have their defaults, `diff_panel` is read as `diff_sidebar`) and are written back as version `6` on the next save. A file with another version, or one that does not parse, is ignored (defaults apply). It is replaced on the next save, except one with a newer version, which is never overwritten. A new optional key does not change the version.
- `window`: the main window when last moved or resized: its restored (not maximised) bounds in logical pixels, whether it was maximised, and the stable ID of its display (`null` where there is none). Absent: 1100 by 760, centred. At start it is kept to its display (else the one showing most of it): no larger than it, wholly inside it, at least 480 by 320; a window that would barely show anywhere is centred on the primary display. Full screen is not restored, and Wayland ignores the position. On macOS the position is relative to the top left of the window's own display (as GPUI 0.3.0 reports it), so it is applied to that display only, or to the primary one when that display is gone.
- `split_diff`: whether diff tabs show two columns. Default `false`.
- `sidebar.collapsed`: whether the ticket sidebar is hidden. Default `false`.
- `sidebar.width`: sidebar width in logical pixels, at least 200 on read and write, with no upper limit in the file. Default `300`.
- `diff_sidebar.collapsed` and `diff_sidebar.width`: the same for the right-hand diff sidebar. Defaults `true` and `360`; the same lower limit. A width belongs to its panel, whichever side `[panel_sides]` puts it on.
- `panel_widths`: per panel `name -> [width, had]` in logical pixels: its width and the width it had before sharing. Both at least 200, no upper limit. `tickets`, `diff`, `todo`, `ghosts` and `plan` are always there after loading; a missing or unusable entry is `[w, w]` with `w` from `sidebar.width`, `diff_sidebar.width`, `320`, `320` and `320`. `settings` (the Settings column) is there once it has been opened as a column; without it the column is 300 wide.
- `diff_wrap`: whether the Diff wraps long lines. Default `false`.
- `panel_order`: `tickets`, `diff`, `todo`, `ghosts`, `plan` and `settings`, the one opened longest ago first; in a window too narrow for all, that decides which gives way. Absent or unknown names: those count as the oldest, in the order above. Older builds skip `settings`. Whether Settings is open is not saved.
- `tabs`: the document, diff, File and graph tabs open in any window, in order; reopened in the main window at start. A `doc` or `file` tab whose file is gone is skipped; with Tickets off, `doc` and `graph` tabs are not opened but stay listed. Terminals are never listed. `title` and exactly one of `doc` (the file the viewer shows), `file` (the text file a File tab edits; unsaved edits are never stored), `graph` (the ID of the Ticket whose graph the tab draws; zoom and position are not stored) or `diff`: `{ "session", "file" }` for one Session's diff, or `{ "ticket", "repo", "file" }` for the whole-Ticket diff (`repo` only when needed, `ticket` ignored when `session` is present), or `{ "repo", "file", "from", "to" }` for a diff sidebar range (`from` and `to` are commit or tree IDs; no `to` means the working tree). A diff whose snapshot or repository is gone shows the reason in the tab. Entries that do not parse are skipped.

## Restore file

`<local app data>/restore.json` (`KILN_DATA_DIR` overrides the data folder) records the open terminals for "Restore last Sessions" ([ADR-0017](adr/0017-restore-last-sessions.md)). Written atomically (temp file, then rename). It holds no titles, commands, prompts or terminal text; document, diff and File tabs are in `ui.json`.

```json
{
  "version": 1,
  "pid": 4242,
  "saved_at": "2026-12-23T10:00:00Z",
  "windows": [
    { "kind": "main", "tree": { "split": { "axis": "row", "ratio": 0.5,
      "first": { "pane": { "active": 0, "tabs": [
        { "kind": "claude", "cwd": "/work/repo", "session": "01a297f1437c943970f2", "binding": { "kind": "ticket", "id": "kiln-12" } } ] } },
      "second": { "pane": { "active": 0, "tabs": [ { "kind": "shell", "cwd": "/work" } ] } } } } }
  ]
}
```

- `pid`: the Kiln process that wrote it. While it runs (a process of the same program), another Kiln neither writes the file nor offers anything. `restore.lock` beside it is held while the owner is checked and the file written.
- `windows`: the main window first; `kind` is `main` or `detached`. A window without terminals is left out.
- `tree`: `split` (`axis` `row` or `column`, `ratio` the share of `first`, `first`, `second`) or `pane` (`tabs`, `active`).
- A tab: `kind` `claude` or `shell`, `cwd`, and when the terminal has them `session` (the Kiln Session ID) and `binding` (as in `session_started`), and `number` (what the Session bar showed; optional, absent in files of older builds, and a restored terminal gets it back when it is free). A shell of an added Claude account also has `account` (the account's id in Settings; optional, absent for your own login and in files of older builds); it comes back under that account, and stays on offer when Settings no longer has it.
- A file whose `pid` is not a living Kiln and that has a terminal in it is moved to `restore-last.json`, replacing the one there, at start (and before the first write of a process that outlived the owner). `restore-last.json` has the same format and is the offer: it stays until it is used, dismissed, or replaced by a later run that had terminals.
- A file with another `version`, or one that does not parse, offers nothing and is replaced.

The offer reads, per Claude tab, the Session's event log: the conversation is the last main-agent `session_id` (only ASCII letters, digits and `-`), its transcript the `transcript_path` sent with it. A resumed Session without a hook event yet has its `resumed_from` as the conversation, and the transcript another Session's log names for it.

## Continue fresh file

`<local app data>/fresh.json` remembers, by Kiln Session ID, which "Continue fresh" suggestions were closed and which Session took over. Written atomically.

```json
{ "version": 1, "sessions": { "01a297f1437c943970f2": { "closed": ["size"], "continued_in": "01a297f99999943970f2" } } }
```

`closed` holds `size` and/or `expired`; either key of a Session may be missing. A file that does not parse counts as empty and is replaced by the next write. One with a higher `version` counts as empty and is left as it is. Only the newest 200 Sessions are kept.

## Usage file

`<local app data>/usage.json` (`KILN_DATA_DIR` overrides the data folder) caches the token usage read from the agents' transcripts (the `transcript_path` of the hook payloads; one named by several Sessions, after a resume, counts once, for the newest Session ID), so startup does not read them again, and keeps the limits and cost read from the statusline snapshots (below). Deleting it costs a re-read of the transcripts of Sessions from the last 7 days and loses the cost history. Written atomically (temp file, then rename), at most every 30 seconds while the app runs and when it quits.

```json
{
  "v": 2,
  "transcripts": {
    "/home/u/.claude/projects/p/abc.jsonl": {
      "session": "01a297f1437c943970f2",
      "offset": 48213,
      "samples": [[1797847200, 100, 20, 0, 1000, "msg_01|req_01", "claude-opus-5-6"]]
    }
  },
  "limits": { "five_hour": [1797847200123, 23, 1797860000] },
  "account_limits": { "<account id>": { "five_hour": [1797847200456, 61, 1797860000] } },
  "costs": { "<claude session_id>": { "total": 1250000, "at": 1797847200123, "samples": [[1797847200, 250000, "claude-opus-5-6"]], "account": "<account id>" } },
  "sessions": { "01a297f1437c943970f2": "<account id>" }
}
```

- `v`: format version, currently `2`; `1` is still read, its figures as the first account's. A missing, unreadable or other-version file counts as empty and is replaced by the next write. A Kiln that writes `1` counts a `2` file as empty.
- Added in `v` 2, by account (ADR-0019): `limits` is the first account's alone and `account_limits` has the further ones, in the same shape; a cost's `account` is absent for the first; `sessions` maps a Kiln Session ID to the account of its record, `""` for the first; it is written only for Sessions with samples, and another Session's account is read from its event log again. A removed account keeps its ID and figures until they age out, but they are shown and counted nowhere while it is not in Settings (a missing or unreadable settings file keeps everything).
- Key: the transcript path as the hook payload gave it. `session`: the Kiln Session ID it was seen in. `offset`: the byte offset after the last whole line read; the next read resumes there, and a transcript that got shorter is read again from the start.
- `samples`: one per assistant message of the last 7 days, `[unix seconds, input_tokens, output_tokens, cache_creation_input_tokens, cache_read_input_tokens, key, model]`. `model` is `message.model` without a context suffix such as `[1m]` or a date suffix such as `-20251001`, or `null` when missing or `<synthetic>` (shown as `unknown`). `key` is `message.id`, `|`, `requestId` (either part may be empty) or `null` when the line had neither. A message written more than once (streaming) is one sample holding the largest value of each count. Lines that are not assistant messages with `usage` and a `timestamp` are skipped.
- Sub-agents: `<transcript without .jsonl>/subagents/*.jsonl` are read too, as entries of their own with the same `session`. A `key` found in several files of one Session counts once.
- Added in `v` 1: `model`, and the third element of a cost sample; an older Kiln ignores them, and drops them when it saves the file. A transcript entry with a row of six elements is read again from the start once if its file exists, else its rows stay `unknown`.
- Periods: today (since 00:00 UTC), the current 5-hour window (it starts at the first message after the previous window ended and is empty once five hours have passed with no message) and the last 7 days. All four counts are added, so `total` includes cache reads.
- `limits` (optional): the newest reading of `five_hour`, `seven_day` and `spend_limit`: `[unix milliseconds of the snapshot, percent used (rounded), reset in unix seconds or null]`. A reading is shown until its reset (without one: 5 hours, 7 days, 31 days).
- `costs` (optional): per Claude Code `session_id`, `total` is its last `cost.total_cost_usd` in millionths of a dollar, `at` that snapshot's time, and `samples` the increases of the last 7 days (`[unix seconds, millionths, model]`; `model` is that snapshot's `model.id`, as above, or `null`; approximate, as Claude Code reports cost per session, sub-agents included). A total that went down counts from 0. Older files without these keys read as empty.

## Savings marks

`savings.toml` in local app data holds the changes that should save tokens (56.2), with `savings.lock` beside it:

```toml
v = 1

[seen]
trim_output = "on"
"models.build" = "sonnet"
kit = "0.1.0"

[[savings]]
at = "2026-12-24T10:00:00Z"
name = "models.build: haiku -> sonnet"
```

- `seen` is the trimming switch (`trim_output`), each `[models]` value (`models.<job>`) and the Kit version (`kit`, Kiln's own: the package version, `-` and 12 hex digits of SHA-256 over the Kit's built-in file names and texts) as last seen. It is compared when the Settings page saves and when a Claude Session starts; each value that differs adds a mark. A value seen for the first time adds none, and neither does replacing a `kit` of exactly `0.0.0`, the older form. The Settings page first compares with the Settings on disk before the save, so that even its first change is marked.
- A saved proposal adds a mark, and so do a saved Script card and `kiln usage mark`.
- Unknown top-level keys are kept. A file that does not parse, or has another `v`, is left alone and no mark is added.

## Recovery copies

`recovery/` in local app data. Written only when the system ends Kiln (Dock Quit, logout, shutdown) while a File tab or a Working Doc edit has unsaved changes. Kiln never writes the edited file for this, and never reads or deletes these files.

- `<unix millis>-<n>-<file name>`: the unsaved text as UTF-8. For a File tab, the whole file as the editor held it (no BOM; the file's line endings are not applied). For a Working Doc, only the source of the paragraph, heading or list item being edited.
- the same name plus `.source.txt`: the full path of the edited file.

## Pasted pictures

`pasted/` in local app data. A picture pasted into a terminal is saved as `<yyyy-mm-dd>-<hhmmss>-<n>.<extension>` (UTC; `n` starts at 1 and counts up while the name is taken). The extension is the clipboard's format (`png`, `jpg`, `webp`, `gif`, `svg`, `tif`, `ico`, `pnm`); a BMP is saved as PNG. A file over 32 MB is not written. At each start Kiln deletes the files last written more than 7 days before.

## Statusline snapshots

`<local app data>/statusline/<session>.json` is the latest statusline input of a Session, written by `kiln-hook statusline` (temp file, then rename). One line: `{"v":1,"ts":"<RFC 3339 UTC>","session":"<session id>","payload":{...}}`, `payload` being the JSON Claude Code sent. Kiln reads `session_id`, `rate_limits.{five_hour,seven_day,spend_limit}.{used_percentage,resets_at}`, `rate_limits.spend_limit.{used_usd,limit_usd,period}`, `cost.{total_cost_usd,total_lines_added,total_lines_removed}`, `model.{id,display_name}`, `context_window.used_percentage` and `prompt_cache.{expires_at,ttl,warm,caching_observed}`; any of them may be missing. The per-Session ones are keyed by the line's `session` and are not copied to `usage.json`. The idle notification's text also uses `prompt_cache.{warm,expires_at}` (`expires_at` in unix seconds; ignored when past or more than 65 minutes ahead). Files older than 7 days are deleted.

Hook handlers on Windows use exec form (`command` is the bare path, `args` is `[]`; Claude Code 2.1.139 or newer), so no shell reads the path; on macOS and Linux `command` is the quoted path, run by `sh`. `statusLine` has no `args` field, so it is a shell string: unquoted when the path needs none, else `'<path>' statusline` for Git Bash and `sh`, or `& '<path>' statusline` when Windows has no Git Bash (PowerShell).

The wrapper is the `statusLine` of the generated `--settings` file (`<local app data>/agent/claude-settings.json`, or `claude-settings-<hash>.json`, with `-full` before the hash or the extension for full output, when the user's `statusLine` sets `padding`, `refreshInterval` or `hideVimModeIndicator`, which are copied). It then runs the user's own statusline command (first of `.claude/settings.local.json`, `.claude/settings.json`, `~/.claude/settings.json` or `$CLAUDE_CONFIG_DIR`) with the same stdin and prints its output if it exits 0 within 5 seconds. The user's files are only read.
