# Each Claude account has its own config folder; the rest is shared

_2026-12-23. Asked by the user. Not built yet (Phase 51)._

The user wants Sessions of several Claude accounts side by side, by signing in and not by typing paths. Skills, agents, rules, settings, cards, todos and Scripts are the same for all. Only the login, the conversations and the limits are separate.

Claude Code keeps everything of a user in one folder, set by `CLAUDE_CONFIG_DIR`, and documents one folder per account for this. So Kiln makes a folder per further account in local app data, starts `claude auth login` with it, and links or copies the shared parts from the user's own folder. That first folder is used as it is.

- Kiln never reads, copies or stores a credential. Claude Code does the signing in.
- The first account's files are the source. A change made in another account's copy is kept as a backup when both changed, not merged.
- A running Session keeps its account.

## Considered Options

- **Switching one folder between logins**: rejected; two accounts could not work at the same time.
- **Tokens in environment variables**: rejected; Kiln would hold credentials.
- **Copying everything once**: rejected; the copies would drift apart, against what was asked.

## Consequences

- New files that Claude Code adds to its folder are not shared until Kiln knows them.
- Removing an account deletes its conversations on this PC, after asking. Not those of the first account, which ADR-0031 lets the user remove.
- Kiln reads three fields of `.claude.json` (display name, full name, email) to name an account, and no credential.
