# kiln CLI

`kiln` works on a Workspace's Ticket files directly (through the same round-trip-safe code the app uses) and keeps the index current; the app does not need to be running.

## Global

- Workspace: `--workspace <path>`, else `KILN_WORKSPACE`, else the nearest folder above the current directory with `.kiln/`, else the Workspace path in Settings.
- `KILN_CONFIG_DIR` / `KILN_DATA_DIR` override the Settings and index locations (tests use these).
- Exit codes: `0` ok, `1` error (bad usage, invalid value, ambiguous ID, I/O), `2` Ticket or Session not found.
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
| `ac <ID> <n> [--undo] [--json]` | Ticks acceptance criterion `n` (from 1, see `docs/FORMATS.md`, "Acceptance criteria"); `--undo` unticks it. Only the character between the brackets changes, `updated` stays, and an already ticked one is left as it is. Prints the ID (`--json`: the Ticket, see below). Exit 1 when there is no criterion `n`. A Session running it on a Ticket outside its plan raises a drift card, as `update` does. |
| `session list [--json]` | This Workspace's Sessions, newest first. |
| `session show <session> [--json]` | One Session with a summary of its events. |
| `session events <session> [--json]` | Every event of a Session, in log order. |
| `session checks <session> [--json]` | The test, build and lint runs the Session ran, newest first, and which `[[checks]]` entries were skipped (`docs/FORMATS.md`, "Proof of checks"). |
| `session warnings <session> [--json]` | Destructive commands the Session ran or asked to run, and files or a checkout it shares with other live Sessions, newest first (`docs/FORMATS.md`, "Warnings"). |
| `session card <session> [--json]` | What the live card of the Session says: the last prompt, why, the open call, plan, permission, changed files, checks, warnings, the final message, the phase clock and the context fill (`docs/FORMATS.md`, "Session card"). Unknown parts are left out. |
| `session result <session> [--json]` | The agent's final message of a Session (what a result card shows): the last main-agent `Stop` payload's `last_assistant_message`, else the transcript's last assistant text. Exit 1 when there is none. |
| `session attach <session> [--json]` | Appends that message and a facts line to the Session's Ticket's Working Doc as `## Result: Session <short id> (<date time>)` (to `results.md` beside an HTML or URL Working Doc; see `docs/FORMATS.md`, "Working Doc"). Needs an ended, non-Scratch Session. Resolves the Session's open result card with `attach`. Attaching twice writes once. |
| `ticket prefs <ID> [--result-cards on\|off] [--json]` | Shows or sets the Ticket's (or External ticket's) preferences, kept in `ticket_prefs.json`: `--result-cards` turns the session result Info card on or off (default on). |
| `review <session> [--json]` / `review --ticket <ID> [--repo path] [--json]` | Runs the configured reviewer (Settings `reviewer_cli`) over the Session's or Ticket's diff, blocking until it ends or `review_timeout_secs` passes, and raises Decision cards for the findings (see `docs/FORMATS.md`, "Reviews"). One review per Ticket at a time. `--json`: `{review, status, exit, findings, cards:[{id,kind,title}], error, dir}`. Exit 1 when no reviewer is set, the diff is empty, or the review fails. |
| `cards list [--open\|--all] [--kind decision\|info] [--ticket <ID>] [--json]` | This Workspace's cards, oldest first: open ones (the default, `--open`) or all, optionally of one kind or about one Ticket or External ID (case-insensitive). Reads new Session events first, so drift and result cards are up to date. |
| `cards show <card> [--json]` | One card (ID or unique prefix). |
| `cards deliveries [--all] [--json]` | Accepted review findings still waiting to reach the agent (`--all`: delivered and cancelled too). The running Kiln app sends them when the Session's agent is idle (see `docs/FORMATS.md`, "Deliveries"). |
| `cards cancel-delivery <card> [--json]` | Gives up on a pending delivery; the card stays resolved. Fails when it is not pending. |
| `diff <session> [--stat\|--patch <file>] [--json]` | What one Session changed, from its git snapshots (see Git below). `--stat` (the default) lists the changed files; `--patch <file>` prints that file's unified patch. A Session still running is compared with a snapshot taken now ("so far"). Takes the end snapshot of Sessions that just ended. Outside git it prints `not a git repo`. |
| `diff --ticket <ID> [--json]` | The whole-Ticket diff: from the earliest start snapshot to the latest end snapshot among the Ticket's Sessions, one entry per repository. |
| `timeline <ticket> [--session <id>] [--json]` | What happened on a Ticket over all Sessions bound to it now, oldest first: Sessions started and ended, prompts, edits, check runs, commits and decisions (see Timeline in `docs/FORMATS.md`). `<ticket>` is a Ticket ID, a unique prefix or an External ticket ID. `--session` keeps one Session, and works without a Ticket. |
| `activity <session> [--by-file] [--json]` | What a Session read, edited, created, searched and ran, from its event log (see File activity in `docs/FORMATS.md`). Chronological by default; `--by-file` groups by file with read and edit counts, most recently touched first. A file the diff shows as added is `created`. |
| `usage [--ticket <id> \| --session <id> \| --account <account>] [--json]` | With more than one account there is a part per account, headed by its name; `--account` takes `first` (your own login), a name or ID from Settings, or the name shown, and prints that part alone; an exact ID from Settings always means that account, and any other text that fits more than one account is an error that lists each with its ID. The name shown is the nickname from Settings (unless it is the account's email), else the display name, full name or email of the account's `.claude.json`, else `Main account` or `Account N`; two equal names show their emails. The limits and cost estimate Claude Code reports, and token usage of this Workspace's Sessions from their transcripts: totals and per Session for today (UTC), the current 5-hour window and the last 7 days. The first line is the Ticker's usage text. Reads new transcript lines and statusline snapshots first and keeps `usage.json` (docs/FORMATS.md, "Usage file"). Kiln computes no prices of its own. |
| `retro run [<session>] [--facts] [--json]` | The retro (ADR-0024). Without a Session: reads the waiting ones one at a time, oldest first, with one `claude -p` call each on the `retro` model, until the 5-hour limit is over 80% or a call fails. With one (ID or unique prefix): reads that ended Session now, whatever it used and however full the limit is. Both need `[retro] on`. `--facts` prints the facts (of the Session, or `[{session, facts}]` for the waiting ones) as JSON, calls nothing and works with the retro off. `--json`: a record, or `{read: [record], waiting, stopped}`. |
| `retro show <session\|ticket> [--json]` | A Session's record (docs/FORMATS.md, "Retro record"), or the records of a Ticket and its sub-Tickets added up: `{ticket, sessions, tokens, cost_micros, difficulty, findings, Retro}`, where `difficulty` is the mean weighted by tokens used. No model is asked. |
| `retro list [--json]` | Every record and what the retro itself used. `--json`: `{sessions: [record], Retro: {calls, tokens, cost_micros}}`. |
| `scripts candidates [--session <id>] [--last <n>] [--json]` | Command paths worth saving as Scripts in the newest `n` Sessions (default 20; see Script candidates in `docs/FORMATS.md`). `--session` looks at that Session and the ones before it and keeps what it took part in. JSON: `{"candidates": [{"key", "kind": "repeated \| long \| lookup", "steps": [{"tool", "preview"}], "occurrences": [{"ts", "session", "records"}], "maybe_secret"}]}`; `preview` is `null` for text that looks secret. |
| `git prune [--older-than <days>] [--json]` | Deletes the snapshot refs of Sessions that ended more than that many days ago (default: twice `done_retention_days`, at least 7). |
| `decide ...` | Raises a Decision card for this Session (see Decide). |
| `cards put-aside <card> [--undo] [--json]` | Marks an open card for later (`--undo` takes it back). It stays open. |
| `cards resolve <card> <option> [--text "..."] [--json]` | Agent Decision cards also take `other` (needs `--text`) and `decline`, `--text` (at most 1,000 characters) adds a note, the answer is queued for the Session, and the Session that raised the card cannot resolve it (`KILN_SESSION`). Picks one of an open card's option keys and carries it out (Skill and hook proposals: `save_project` and `save_all` take `--text` as a new name, and stop before asking when the name is taken, listing what is there; Script cards: `save` prints the whole command to stderr and asks `[y/N]` on an interactive terminal, failing without one, `dismiss` keeps it from coming back; drift: `rebind`, `keep`, `discovered`; review findings: `accept` queues it for the Session's agent, `dismiss` only records the call and keeps the finding from coming back; a Ghost approval card: `yes` or `no`, and `yes` fails in a Session; see `docs/FORMATS.md`, "Cards" and "Reviews"). Fails (exit 1) when the card is resolved already or has no such option; exit 2 when no card matches. |


## Repository and agent-ready

`show` prints `repo` with the Ticket it comes from when a parent names it (`--json`: `repo`, `repo_from`, `repo_path`, `agent_ready`, `allowed_by`), and says why when Settings does not know the value. `repo` is set in the Ticket detail or in the file; there is no flag for it.

`agent-ready` is the user's to set. Outside a Session, `create --label agent-ready` and `update --add-label agent-ready` allow a Ghost to work on the Ticket. In a Session (`KILN_SESSION` set) the label is not added; a card asks "Let a Ghost work on <ID>?" instead and stderr says so. The rest of the command still happens. The approval covers the repository and folder the Ticket meant when it was given: a change of its `repo`, of a parent's, or of the folder in Settings ends it, a change of the body does not. The card names both, and its `yes` is refused once they differ. Removing the label takes the approval back. A label written into the file allows nothing (`show` prints `ghost: not allowed by you`).

A yes on a parent Ticket covers the Tickets below it, with or without the label: those whose ID continues the parent's (`kiln-7.2.1` below `kiln-7`), also added later, and others that were below it when the yes was given, with the Tickets added below those later. A Ticket whose ID does not continue the parent's loses that cover when it leaves the tree and, moved back by an agent, asks again; so does a Ticket whose ID continues that of a moved-in one but was not below it (it left, or was outside when you moved that one in). A Ticket an agent moves out from under a switched-off one, with what is below it, asks until you move it with `update --parent` or say yes. They need the same repository and folder. `show` names the Ticket whose yes counts (`ghost: allowed by kiln-1`, `--json` `allowed_by`, the Ticket itself for its own yes, `null` when not allowed). Outside a Session, `update --parent` into such a tree covers the moved Ticket and what is below it; in a Session it raises the card instead. Removing the parent's label ends the cover. A sub-Ticket the user switched off in the app is not covered, nor is anything below it (`ghost: not allowed by you` where it has the label, `allowed_by` `null`), until the user allows that sub-Ticket again: its switch, its card's `yes`, or `update --add-label agent-ready` outside a Session. `update --remove-label agent-ready` does not switch a covered Ticket off.

## Decide

An agent asks the user to decide something ([ADR-0014](adr/0014-agents-raise-decision-cards.md)). It raises a Decision card, prints its ID and returns without waiting.

```
kiln decide --question "Keep the old parser?" --answer "Keep it until the tests pass." \
  --option "Keep|A smaller diff|No new bugs|I leave the parser as it is" \
  --option "Replace|More review time|Clearer errors|I rewrite the parser now" \
  --recommend 1 [--urgent] [--file src/a.rs:7]... [--diff] [--image shot.png] [--mock page.html] [--replaces <card>] [--label <label>]
kiln decide --json-input <file|->
```

Both forms take `--check` (validate only, write nothing; prints `ok`) and `--json`. In PowerShell write the command on one line, or pass JSON as a file: Windows PowerShell 5.1 pipes non-ASCII text as `?`. Files may be UTF-8 (with or without BOM) or UTF-16.

```json
{"question": "Keep the old parser?", "answer": "Keep it until the tests pass.",
 "options": [
   {"label": "Keep", "gives": "A smaller diff", "gets": "No new bugs", "effect": "I leave it", "recommended": true},
   {"label": "Replace", "gives": "More review time", "gets": "Clearer errors", "effect": "I rewrite it"}],
 "urgent": false, "evidence": {"files": ["src/a.rs:7"], "diff": true, "image": null, "mock": null}, "replaces": null,
 "label": "decision"}
```

| Field | Rule |
| --- | --- |
| question | at most 80 characters, ends in `?` |
| answer | one sentence, at most 25 words |
| options | 2 or 3, exactly one recommended |
| label (of the card) | `decision` (also when left out), `skill`, `hook` or `script`; the other labels are Kiln's own |
| label / gives, gets / effect (of an option) | at most 40 characters / 12 words each / 25 words |
| files, image, mock | must exist inside the Session's repository (its folder outside git) or the Workspace; relative to the current folder; at most 5 files; the image is a PNG or JPEG of at most 5 MB; the mock-up is an `.html` or `.htm` file of at most 2 MB |

A mock-up opens from the card in its own window. It has no network and reads only its own folder, following no link or junction, so keep its scripts, styles and images beside it. On macOS its scripts do not run, and a `preconnect` or `dns-prefetch` tag can probably still reach a server there (it cannot send file contents; untested on a Mac).

- All text is one line per field, with escape sequences, control and invisible characters removed. `--option` cannot contain `|` inside a part; use JSON.
- The Session comes from `KILN_SESSION`, which Kiln sets in its agent terminals; without it the command fails (exit 1).
- The same question already open in the same Session returns that card (with `--replaces`, the replaced card is still resolved; retrying a `--replaces` that went through returns its card). A Session has at most 3 open cards raised this way; `--replaces <card>` swaps one of them, keeping its place.
- Exit 2: a rule is broken (all of them are listed on stderr, nothing is written) or the Session is unknown.
- `--json` prints the `<card>` (see Cards) plus `"existing": true|false`; with `--check`, `{"ok": true}`.

## Propose

An agent proposes a Skill, a hook or a Script ([ADR-0022](adr/0022-saving-skills-and-hooks.md)). It raises a card, or adds to the open one, prints its ID and returns.

```
kiln propose skill|hook|script --file <draft> --why "..." [--check] [--json]
```

| Kind | Draft |
| --- | --- |
| skill | a `SKILL.md`: frontmatter with `name` (`a-z 0-9 -`, at most 64) and `description`, then the text |
| hook | JSON: `{"event": "PostToolUse", "matcher": "Edit\|Write", "command": "sh {script}", "script": {"name": "format.sh", "content": "..."}}`; `matcher` and `script` are optional, `{script}` stands for the quoted path the script is saved at |
| script | the commands; a `.ps1` file is PowerShell, anything else Bash |

- The draft is a plain file (no link) of at most 8 KiB (8192 bytes), UTF-8. A BOM is dropped and CRLF read as LF. Control and invisible characters and what looks like a secret (the words Script candidates use, such as `token` or `password`) are refused. `--why` is one line of at most 25 words.
- Exit 2: every broken rule is listed, nothing is written. It needs `KILN_SESSION`, as `decide` does.
- The same proposal (a Skill's name, a hook's event, matcher, command and script, a Script's text) adds its sighting to the open card. After "No" it is refused. A Session has at most 3 open proposals. A `SKILL.md` with `hooks:` or `allowed-tools:` is refused, and `{script}` in a hook's command must not be quoted.
- The card holds the draft's path and SHA-256: the file must stay as it is until the card is answered. A changed or missing draft cannot be saved; proposing again replaces the card.
- Only the user answers: with `KILN_SESSION` set `resolve` is refused. Skill and hook cards take `save_project`, `save_all` and `dismiss`; `resolve` prints everything it would write and asks `y/N` on an interactive terminal. `--text <name>` saves under a new name when the name is taken.
- `--json` prints the `<card>` plus `"existing": true|false`; with `--check`, `{"ok": true}`.

## Ghosts

[ADR-0021](adr/0021-ghost-sessions.md).

```
kiln ghost list [--json]
kiln ghost start [<ticket>] [--json]
kiln ghost stop [<ticket>] [--json]
kiln ghost log [<ticket>] [--json]
kiln stage implementing
```

- `start` directs the Ghosts in this process until nothing is left to start or run; runs that wait for a card, or for a pull request, stay saved. It needs `[ghosts] on`. Only one director works on a data folder. With a Ticket it lets that Ticket's stopped run go on, or its failed one start over; without, every stopped run.
- `start` beside a director of the same Workspace (the app, or another `start`) hands it the wish instead, waits up to 5 s for it to be taken and exits 0; a Ticket with no run must be allowed for Ghosts, else it fails with "<id> is not allowed for Ghosts". `--json` then prints `{"ticket","handed_over":true,"taken"}`, `ticket` being `null` for all stopped Ghosts. It fails while the director works on another Workspace, naming it.
- `stop` asks the director to end that Ticket's step, or every step, and to start no more. The worktree stays. `start` takes the request back. With a Ticket it stops the run of the current Workspace, else that of the one other Workspace that has a run of it; it fails when several others do, naming them, and when none has a run. Without a Ticket it stops everything in every Workspace.
- Ctrl-C on `start` ends the running steps; their runs go on at the next `start`.
- `start` and `stop` are refused where `KILN_SESSION` is set.
- `list` shows the runs of every Workspace, with a `workspace` column when they come from more than one. `list --json` is an array of `{"workspace", "ticket", "stage", "label", "running", "stopped", "cards", "pr", "tokens"}`, where `pr` is the pull request that holds the Ticket's commits, also when it was opened for another Ticket of a shared branch; `log --json` of `{"ts", "ticket", "stage", "note"}`; `stop --json` is `{"stop"}`. `start --json` prints log arrays as they grow, or the object above beside a director.
- `stage` is the builder's: it says that the Ghost changes code now. It needs `KILN_SESSION`.

## Todo

The user's todo list, `todo.md` in the Workspace (`docs/FORMATS.md`, "Todo list"). Open items are numbered from 1, highest priority first; the order is the priority. Numbers are read from the file at the moment of the command, so list again after any change.

| Command | Effect |
| --- | --- |
| `todo [--json]` | Lists the open items: number, priority, text. `--json`: `{"open":[{"n":1,"text":"...","priority":"high","done":false}],"done":[{"n":null,...}]}`. |
| `todo add "<text>" [--high\|--low] [--json]` | Adds an item at the end of Medium, High or Low. |
| `todo done <n> [--json]` | Ticks item `n` off (moves it under `## Done`). |
| `todo move <n> --to <m> [--json]` | Item `n` becomes number `m` and takes the priority of the item that has that number now. |
| `todo move <n> --high\|--medium\|--low [--json]` | Moves item `n` to the end of that priority. |

Every change prints the list as it is afterwards.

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

## Sessions

`<session>` is a Session ID or a unique prefix of one. Session commands read the event log (`docs/FORMATS.md`, "Event log") and need no running app.

`session list --json` prints `{"sessions": [<session>, ...]}`; `session show --json` prints `<session>` plus `summary`:

```json
{
  "id": "01a297f1437c943970f2",
  "state": "starting | running | ended",
  "binding": {"kind": "ticket", "id": "kiln-12"},
  "workspace": "/canonical/workspace", "cwd": "/work/repo", "agent": "claude",
  "branch": "ux-12-fix | null", "terminal": 3,
  "started_at": "2026-12-21T10:00:00Z", "last_event_at": "... | null",
  "ended_at": "... | null", "end_reason": "other | terminal exited | stale | start failed: ... | null",
  "exit_code": 0, "agent_session": "id of the agent's current conversation | null",
  "events": 6, "subagent_events": 0, "prompts": 1, "tools": 1, "skipped_lines": 0,
  "summary": {
    "by_type": {"user_prompt": 1, "pre_tool": 1},
    "tools": {"Bash": 1}, "first_prompt": "text | null", "log_lines_skipped": 0
  }
}
```

`binding` is `{"kind": "ticket", "id": "kiln-12"}`, `{"kind": "external", "id": "UX-12", "url": "https://..."}` or `{"kind": "scratch"}`. `events` counts hook events (sub-agent ones included in `subagent_events` too); `tools` counts main-agent `PreToolUse` events.

`session events --json` prints `{"session": "<id>", "skipped": 0, "events": [...]}`, each event:

```json
{"ts": "2026-12-21T10:00:00.250Z", "source": "hook | kiln", "type": "pre_tool",
 "subagent": false, "tool": "Bash | null", "summary": "Bash cargo test", "raw": {}}
```

`type` is one of `session_start`, `user_prompt`, `pre_tool`, `post_tool`, `tool_failed`, `permission_ask`, `notification`, `stop`, `subagent_stop`, `session_end`, `unknown` (source `hook`; `raw` is the hook payload) or `session_started`, `session_rebound`, `session_ended`, `terminal_attached`, `terminal_exited`, `start_failed` (source `kiln`; `raw` is `null`).

`session checks --json` prints:

```json
{
  "session": "01a297f1437c943970f2",
  "checks": [{
    "started_at": "2026-12-23T10:00:00Z", "ended_at": "... | null", "duration_ms": 926,
    "command": "cargo test", "kind": "test | build | lint", "scope": "kiln/*",
    "outcome": "pass | fail | running | stopped | unseen",
    "counts": {"passed": 745, "failed": 0, "skipped": 1, "total": 745},
    "changed_after": 0, "subagent": false
  }],
  "skipped_entries": ["[[checks]] entry 2: no `match`"]
}
```

`duration_ms` and `counts` can be `null`.

`session warnings --json` prints:

```json
{
  "session": "01a297f1437c943970f2",
  "warnings": [{
    "id": "01a297f1437c943970f2:5120:0", "at": "2026-12-23T10:00:00Z",
    "kind": "git | files | database | same_file | same_checkout",
    "state": "asked | ran | failed",
    "command": "git reset --hard", "other_session": null, "path": null,
    "subagent": false, "hidden": false, "text": "Ran `git reset --hard`"
  }]
}
```

`other_session` is set for the two collisions, `path` for `same_file`, whose `command` is empty.

`hidden` is `true` when the user chose not to be shown the warning (`hidden_warnings` in `docs/FORMATS.md`, "settings.toml"). It is listed all the same, and without `--json` its line ends in ` (hidden)`, here and in `session card`.

`session card --json` prints, each part present only when known (`session`, `state` and `started_at` always):

```json
{
  "session": "01a297f1437c943970f2", "state": "starting | working | waiting | idle | ended",
  "started_at": "2026-12-23T10:00:00Z", "ended_at": "…", "ticket": "kiln-1", "resumed_from": "…",
  "asked": "…", "why": ["…"], "doing": { "text": "Run the tests", "subagent_calls": 0 },
  "plan": [{ "text": "…", "state": "pending | in_progress | done" }],
  "permission": { "tool": "Bash", "text": "rm -rf out", "subagent": false },
  "finished": "…",
  "changed": [{ "path": "src/a.rs", "added": 3, "removed": 1, "also_sessions": [] }],
  "checks": [], "warnings": []
}
```

`checks` and `warnings` items are as in `session checks` and `session warnings`. `added` and `removed` are `null` for a binary file.

## Search

`kiln search <words> [--ticket ID] [--kind prompt|reply|command|file] [--limit 20] [--rebuild] [--json]`

Finds past Sessions of the Workspace. Every word must occur in the same prompt, reply, command, file path or Ticket line; the last one also matches as a beginning. Quotes keep a phrase together (an argument with spaces, such as `"flux capacitor"`, is a phrase). Case and accents do not count. FTS syntax has no special meaning.

Results are one entry per Session, best match first and the newer first among equals, each with up to three excerpts and the match in `[brackets]`. `--limit` counts Sessions. `--rebuild` empties the search index first; it may be given without words.

`--json`: `{"complete": true, "sessions": [{"session", "ticket", "title", "cwd", "started_at", "excerpts": [{"kind", "at", "text", "marks": [[from, to]]}]}]}`. `marks` are byte ranges of `text`; `ticket` and `title` may be `null`; `kind` may also be `ticket`. `complete` is `false` when not everything has been read yet (never after the CLI's own sync, unless a log ends in an unfinished line being written).

## Git

`diff <session> --json` prints:

```json
{
  "session": "01a297f1437c943970f2",
  "status": "ok | not_a_repo | no_snapshot",
  "reason": "null, or why there is no diff (\"not a git repo\")",
  "diff": {
    "repo": "/work/repo", "from": "<start commit>", "to": "<end commit or live snapshot>",
    "live": false, "sessions": ["01a297f1437c943970f2"],
    "files": [{"path": "src/a.rs", "old_path": null, "status": "M", "added": 3, "removed": 1, "binary": false}],
    "added": 3, "removed": 1
  }
}
```

`diff` is `null` unless `status` is `ok`. `status` is `A` (added), `M`, `D` or `R` (renamed; `old_path` is the previous name); binary files have `null` counts. An empty `files` list is normal. `diff --ticket <ID> --json` prints `{"ticket": "kiln-12", "repos": [<diff>, ...]}` with one `<diff>` (as above, `sessions` listing every contributing Session) per repository. `--patch <file> --json` prints `{"session": "...", "file": "src/a.rs", "patch": "unified diff text"}`.

`activity <session> --json` prints:

```json
{
  "session": "01a297f1437c943970f2",
  "entries": [
    {"ts": "2026-12-21T10:00:11Z", "last_ts": "2026-12-21T10:00:11Z", "kind": "read | edited | created | deleted | searched | command",
     "path": "src/a.rs", "detail": null, "tool": "Read", "subagent": false, "count": 1}
  ]
}
```

`path` is relative to the repository root (absolute outside it) and `null` for `searched` and `command`, whose `detail` holds the pattern or the first 80 characters of the command. `count` merges consecutive identical steps; `ts` is the first and `last_ts` the last of the run. With `--by-file` it prints `{"session": "...", "files": [{"path": "src/a.rs", "reads": 2, "edits": 1, "last_ts": "...", "last_kind": "edited", "subagent_only": false}]}`.

`timeline <ticket> --json` prints:

```json
{
  "ticket": "kiln-12",
  "entries": [
    {"ts": "2026-12-21T10:00:11Z", "session": "01a297f1437c943970f2", "terminal": 3,
     "kind": "edits", "files": ["src/a.rs"]}
  ],
  "unreadable": []
}
```

Every entry has `ts`, `session`, `terminal` (or `null`) and `kind`, plus by `kind`: `session_started` nothing; `session_ended` `reason`; `prompt` `text`; `edits` `files`; `check` `command`, `check` (`test`, `lint`, ...), `scope`, `outcome`; `commit` `hash`, `subject` (each may be `null`); `decision_asked` `card`, `title`; `decision_answered` `card`, `title`, `answer`. `ticket` is `null` with only `--session`. `unreadable` lists the Sessions whose event log could not be read; each is also named in a warning on stderr.

`git prune --json` prints `{"older_than_days": 60, "sessions": 2, "refs": 4}`.

## Result cards

`session result --json` prints `{"session": "<id>", "text": "final message | null", "source": "stop_payload | transcript | null", "facts": "Duration 5m 03s, 1 file changed (+2 -0), exit 0"}`. `session attach --json` prints `{"path": "/ws/tickets/kiln-3/doc.md", "created": false, "redirected": false, "already": false}` (`redirected`: the Working Doc is HTML or a URL, so `path` is `results.md`; `already`: the section was there). `ticket prefs --json` prints `{"id": "kiln-3", "result_cards": true}`; exit 2 when the ID is neither a Ticket nor an External ticket stub. Result cards are `kind: "info"` cards with `meta.type` `session_result` (docs/FORMATS.md, "Cards").

`kiln result --file <FILE|-> [--check] [--json]` hands in what a Session did. It works only inside a Session (`KILN_SESSION`). The file, or stdin with `-`, is one JSON object; only `headline` is required and other keys are refused. Every text is one line.

| Key | Value and limit |
| --- | --- |
| `headline` | at most 80 characters |
| `outcome` | `done` (also when left out), `partial` or `failed` |
| `ticket` | a Ticket of the Workspace; the Session's when left out |
| `added`, `removed`, `changed` | at most 8 items each, 120 characters an item |
| `notes` | at most 5 items, 200 characters each |
| `numbers` | at most 3 of `{"label", "before", "after"}`: label 24 characters, `before` (optional) and `after` 16 |
| `pictures` | `{"path", "caption"}` or `{"before", "after", "caption"}`; caption at most 80 characters |
| `parts` | at most 20, each with these keys (no `parts`) and a `ticket` or a `label` of at most 80 characters |

Pictures are PNG or JPEG files of at most 5 MB each, at most 12 files and 20 MB per card, inside the repository or the Workspace; relative paths start at the current folder. They are copied to `<Workspace>/.kiln/cards/<card id>/`.

`--check` writes nothing and prints `the result is valid` (`--json`: `{"valid":true}`). A hand-in prints `handed in: card <id>` per card (`--json`: `{"cards": [<card>]}`, as `cards show --json`). The card sits at the lowest Ticket that contains the work, and unrelated Tickets get one card each. Handing in again for the same Ticket updates its open card: it replaces the content when only this Session is on it, else it merges (docs/FORMATS.md, "Session result cards"). A refused result prints `error: the result was not handed in:` and one `- rule` line each on stderr, writes nothing and exits with code 2; other errors exit 1.

## Cards

`cards list --json` prints `{"cards": [<card>, ...]}`; `cards show --json` and `cards resolve --json` print one `<card>` (as resolved, for `resolve`):

```json
{
  "id": "01a297f1437c943970f2", "kind": "decision | info",
  "label": "decision | pr | finding | script | skill | hook | result",
  "title": "Is Session 01a297f1437c now working on kiln-2?",
  "body_md": "markdown", "options": [{"key": "rebind", "label": "Switch to kiln-2"}],
  "session": "01a297f1437c943970f2 | null", "ticket": "kiln-1 | null",
  "workspace": "/canonical/workspace", "meta": {"type": "drift"},
  "answer": null, "urgent": false, "evidence": null,
  "created": "2026-12-21T10:00:00Z",
  "put_aside": false,
  "resolved": null
}
```

`resolved` is `{"option": "...", "at": "...", "text": "note or null"}`. `option` can be `passed`: the Session ended or the Ticket is done before the question was answered, and `text` is the card's `answer`.

Cards raised by `kiln decide` fill `answer`, `urgent` and `evidence`, and their options add `gives`, `gets`, `effect` and `recommended` (see `docs/FORMATS.md`, "Cards").

A pull request card (docs/FORMATS.md, "Cards") takes `merge`, `discard` and `chat`, and `cards show` also prints its repository, branch, head commit, changes and checks. `merge` uses the merge method of the repository's settings and only the head commit the card shows. When the card stays open (GitHub's error, a commit pushed since, checks that run or fail) `resolve` prints why and exits 1, with `--json` too; `chat` changes nothing and does not fail. With `KILN_SESSION` set, `merge` and `discard` are refused on every pull request card: only the user presses them. These need `gh`, signed in; Kiln stores no token.

For an open Script card, `cards show` prints every step in full (each line prefixed `  | `), and `cards show --json` adds `"script": {"steps": [{"tool": "Bash", "text": "..."}]}` (or `{"error": "..."}`; `null` for other cards).

`resolved` is `null` while the card is open, else `{"option": "rebind", "at": "2026-12-21T10:05:00Z"}`. `cards list`, `show` and `resolve` also print `"delivery"`: `null`, or for an accepted review finding `{"card": "<id>", "status": "pending | delivered | cancelled", "queued": "<time>", "at": "<time> | null", "terminal": 3 | null, "session": "<id> | null", "ticket": "kiln-3 | null", "title": "...", "text": "what is sent"}`. `cards deliveries --json` prints `{"deliveries": [<delivery>, ...]}` and `cards cancel-delivery --json` one `<delivery>`.

## Usage

`usage mark "<name>"` notes a change that should save tokens, dated now, in local app data (docs/FORMATS.md, "Savings marks"). Kiln sets the others itself: when trimming, a model of a job or the Kit version changes, and when a proposal or a Script card is saved.

`usage savings --json` compares, for each mark, what finished work used before and after it: `{"prices_date": "...", "changes": [{"at": "...", "name": "...", "groups": [{"project": "<folder>", "difficulty": 2, "tickets": <pair>, "sessions": <pair>}]}]}`, newest mark first. `<pair>` is `{"before": <side>, "after": <side>}` and `<side>` is `{"count": 7, "mean": {"output": 0, "stored": 0, "reread": 0, "cost_micros": 0} | null}`: the mean of one Ticket or Session. `stored` is new context (input and cache writes), `reread` what was read again from the cache, `cost_micros` millionths of a dollar at list prices of `prices_date`, `null` when a model has no price. `mean` is `null` on both sides while either has fewer than 5 ("not enough yet" in text). Only the same project (the repository of the Session's folder) and difficulty (the retro's, as a whole number) are compared. A removed Ghost worktree counts for its repository. A Ticket counts when it is Done, in the project that took most of its tokens on this computer. Retro records of other computers count for their Ticket, not as Sessions. Work running at the mark, work without a difficulty and work whose folder is gone are left out. The work differs, so this is a hint, not a measurement.

`usage --ticket <id> --json` prints `{"ticket": "kiln-12", "total": <tokens> | null, "models": {"<model>": <tokens>}, "sessions": 3, "unrecorded": 1}`: everything the Claude Sessions bound to the Ticket (or External ticket) ever used (docs/FORMATS.md, "Usage record"), with transcripts read now for what no record has yet. `sessions` counts them all, `unrecorded` those nothing is known about; `total` is `null` when there is no known Session. `usage --session <id> --json` prints `{"session": "<id>", "ticket": "kiln-12" | null, "total": <tokens> | null, "models": {...} | null}`. Neither writes anything, and neither has cost or limits. `<tokens>` is as below.

`usage --json` prints `{"now": "...", "window": {"start": "...", "end": "..."} | null, "total": <periods>, "sessions": [{"session": "<id>", ...<periods>}]}`, where `<periods>` is `{"today": <tokens>, "window": <tokens>, "week": <tokens>}` and `<tokens>` is `{"input": 0, "output": 0, "cache_creation": 0, "cache_read": 0, "total": 0, "efficiency": null}` (`total` adds all four; `efficiency` is `cache_read` as a share, 0 to 1, of `input` + `cache_creation` + `cache_read`, `null` when that is 0). `"models"` maps each model ID (`unknown` when none was named) to `<periods>` plus `"estimated_cost_usd": {"today": 0.0, "window": 0.0, "week": 0.0}`; each entry of `sessions` has its own `"models"`, without cost. Model tokens add up to `total`; sub-agents are included. Cost per model is approximate: Claude Code reports cost per session, so each increase counts for the model in use at that reading. `window` is `null` when no message arrived in the last five hours. `sessions` lists Sessions with usage in the last 7 days, by ID; their `window` counts use the same window as `total`. The object also has `"summary"` (the Ticker's text, or `null`), `"limits": {"five_hour", "seven_day", "spend_limit"}` (each `{"used_percentage": 41, "resets_at": "..." | null}` or `null`) and `"estimated_cost_usd": {"today": 0.0, "week": 0.0}`. These are the total over all accounts, except `limits` (and `summary`'s limits), which cannot be added and are the first account's. `"accounts"` has an object per account with these same fields plus `"id"` (`null` for the first) and `"name"`; `--account` prints those fields for one account alone, without `id`, `name` or `accounts`. Without `--json` it prints the summary, reset times and cost, then one line per row with compact counts (`1.5k`, `1.2M`).
