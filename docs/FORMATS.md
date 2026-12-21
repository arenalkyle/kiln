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
