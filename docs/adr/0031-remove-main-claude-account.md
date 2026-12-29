# The main Claude account can be removed, its folder never

Status: accepted (2026-12-28)

## Context

ADR-0019 uses the first account's folder as it is and as the source of the shared files. It has no way to remove that account, and it deletes the conversations of an account that is removed.

## Decision

This amends ADR-0019. The rest stands.

- The first account can be removed. Kiln signs it out, or only takes it off its list, as the user chooses.
- Kiln never deletes that folder or anything in it. It stays the source of the shared files.
- `settings.toml` records that the account is removed, and its colour. Adding it again brings it back.
- While it is removed, work that would use it uses the first added account. With no account, Kiln asks for a sign-in.

## Considered options

- **Delete the folder, as for an added account**: rejected; it holds the user's conversations and the files other accounts share.

## Consequences

- Signing out also signs out Claude Code outside Kiln, and removes saved MCP logins and plugin secrets. Kiln says so first.
- An older Kiln build ignores the new keys and lists the account again.
