# Kiln

A lightweight desktop app for agentic work: CLI agents run in Kiln's terminals and Kiln shows what they did and what needs your call.

## Work

**Workspace**:
The folder Kiln works from, holding tickets, conventions, brain notes and scripts. Chosen in settings; any existing markdown folder can be one.
_Avoid_: Vault

**Ticket**:
One unit of work, stored as a markdown file, in one of three states: Not Started, In Progress, Done.
_Avoid_: Issue, task

**Plan**:
A parent Ticket, seen with its Phases.

**Phase**:
A sub-Ticket of a Plan.

**Acceptance criterion**:
A task line under the heading "Acceptance criteria" in a Ticket (ADR-0033).

**Sub-phase**:
An Acceptance criterion of a Phase.

**Todo**:
One line of the user's own quick list, `todo.md` in the Workspace, ordered by priority (High, Medium, Low). Not a Ticket: no ID, no state machine, no Session.
_Avoid_: Task, to-do ticket

**Ticket ID**:
A Workspace prefix plus an incrementing number, e.g. `kiln-12`. Child tickets add a suffix, e.g. `kiln-12.1`.

**Dependency**:
A typed link between Tickets: `blocks`, `parent`, or `discovered-from` (side-work found while on another Ticket). Only `blocks` holds a Ticket back.

**Ready**:
A Ticket that is Not Started and has no unfinished blocker.

**External ticket**:
A ticket that lives in another tracker (e.g. Linear `UX-692`), which Kiln recognises by its ID and attaches Sessions to, without syncing it.
_Avoid_: Linear ticket, synced ticket

**Session**:
One numbered terminal, running an agent or a plain shell, optionally linked to one Ticket. An agent's result may be a diff, an answer, or research for another Session.
_Avoid_: Run, chat

**Ghost**:
An agent Session without a terminal or a number that works on one allowed Ticket in a worktree of its own, one step at a time. It asks only through Cards.
_Avoid_: Background agent, bot, headless session

**Account**:
One Claude login with its own config folder, conversations and limits; skills, settings and the rest are shared from the first account, the user's own (the main account), also while it is removed from Kiln's list.
_Avoid_: Profile, user

**Usage record**:
The tokens one Claude Session used, per model, kept in the Workspace. A Ticket's total is the sum over its Sessions; a Session without a record is "not recorded", never zero.
_Avoid_: Cost, spend

**Session card**:
The live view of one agent Session in the card panel: what was asked, what it is doing, what it changed and what it waits for. Derived from the event log and transcript, never stored, and not a Card: it is not in the card log or any count.
_Avoid_: Status card, live card, result card

**Pop-up**:
A short message at the bottom right that leaves by itself: a warning of the focused Session, or something Kiln has to say.
_Avoid_: Toast, notice line, notification (that is the desktop one)

**Inbox**:
The warnings, errors and limits the user has not seen. An entry stays until "Seen", across restarts.
_Avoid_: Notification centre, history

**Hidden warning**:
A warning the user chose not to be shown again: by a command pattern such as `git checkout *`, or all of the same-file ones.
_Avoid_: muted, filtered, silenced

**Primer**:
The short context a Session's agent receives at start: its Ticket, Working Doc and Scripts.

**Kit**:
The small Claude Code plugin Kiln passes to the Sessions it starts: its lean agents. Nothing is installed in the user's Claude setup.
_Avoid_: Extension, add-on

**Scratch session**:
An agent Session with no Ticket, for ad-hoc questions.

**Working Doc**:
The document a Ticket's agent works from, shown from the status bar; a local file by default, optionally an external link.
_Avoid_: Artifact, spec

**Script**:
A saved command path for a repeated task or multi-hop lookup, recorded so agents reuse it instead of re-searching.
_Avoid_: Recipe, macro

## Attention

**Decision card**:
A card that needs your call, one decision per card.

**Result card**:
A card for finished work with structured content and Kiln's facts ([ADR-0027](docs/adr/0027-result-cards.md)).

**Info card**:
A condensed summary card that needs no action; full text one click away.
_Avoid_: Note, wall of text

**Ticker**:
The thin, horizontally scrolling strip of status and cards beside the terminals.
_Avoid_: Command center, dashboard, newsletter
