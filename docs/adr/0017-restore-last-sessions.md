# Restore last Sessions, on request

_2026-12-23. Decided by the planning agent; the user asked for the button and delegated the open questions._

Replaces the "no layout restore" part of [ADR-0010](0010-sessions-are-numbered-terminals.md). The rest of it stands.

ADR-0010 removed restore because a restored shell looks like the old work and is not. That holds for a restore that happens by itself. This one differs in three ways:

- **Only on a click.** At start Kiln offers "Restore last Sessions" when there is something to restore. Nothing opens otherwise.
- **Claude conversations really come back**, with `claude --resume <conversation>` in the same folder and with the same Ticket. That is the old work.
- **Shells are named for what they are.** The offer says "2 new shells in their folders", never "restored". Their output, history and running programs are not kept, and Kiln does not run any earlier command again.

What is kept: per window the splits and tabs, and per terminal its kind, folder, Kiln Session, conversation and Ticket. It lives in `restore.json` in local app data, written when something changes, so it also covers a crash. No terminal text, prompt or command is stored in it.

- A resumed conversation is a **new Session**, with a new ID, number, log and start snapshot. `session_started` gets an optional `resumed_from`. The old Session stays ended, so its result and diff do not change.
- **The cost is shown before the click**: about how many tokens the next message in each conversation re-reads, and whether its prompt cache has expired. Kiln answers no dialog of Claude Code's own.
- A conversation is not offered when its transcript or folder is gone, or when it is already open; the list says why.
- Only what no living Kiln process owns is offered ([ADR-0016](0016-closing-the-window-keeps-sessions.md)).

## Considered Options

- **Restore by itself at start**: rejected by the user.
- **Claude conversations only**: simpler, but the layout is what takes time to rebuild, and the user asked for it.
- **Continue the old Session** instead of a new one: rejected; its log has an end, an end snapshot and maybe a result card, and all of them would have to be undone.
- **Save the scrollback too**: rejected; it is the part that looks like the old work and is not, and it can hold secrets.

## Consequences

- Work in flight when Kiln closed is lost; the agent sees that its last command did not finish.
- Two Sessions can now name one transcript. Its usage counts for the newest of them and is never counted twice.
- An older Kiln ignores `restore.json` and `resumed_from`.
