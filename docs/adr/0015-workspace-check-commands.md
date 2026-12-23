# A Workspace names its own check commands

_2026-12-23. Decided by the planning agent; the user delegated the open questions of Phase 21._

Kiln recognises test, build and lint runs in a Session by the command ("Proof of checks"). The built-in list cannot know `just ci` or `./run-tests.sh`, so a Workspace can add its own in `.kiln/config.toml`:

```toml
[[checks]]
match = "just ci"
kind = "test"
```

- `match`: the first words of a command, compared word by word after wrappers (`sudo`, `rtk`, `VAR=value`) are taken off. Not a pattern language. `kind`: `test`, `build` or `lint`.
- Workspace entries are tried before the built-in ones.
- Kiln only reads the key; the user edits the file. An entry that does not parse is skipped and named by `kiln session checks`; it never stops the Workspace from opening.
- Nothing in the key is ever run. It only labels commands an agent ran itself.
- `format_version` stays 1: the key is optional, and older versions already keep unknown keys.

## Considered Options

- **Kiln's `settings.toml`**: rejected; the commands belong to the work, and a Workspace shared between machines should keep them.
- **A file in each code repository**: rejected; Kiln puts no files of its own into the user's repositories.
- **Regular expressions**: rejected; a wrong one labels the wrong command, and a false "pass" is the worst outcome here.

## Consequences

- Output of a custom command is read with the same count readers as the built-in ones; without a readable count it shows pass or fail alone.
- One Workspace can hold several repositories, so an entry applies to all of them.
