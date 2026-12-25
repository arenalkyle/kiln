# A Ticket can name its repository

_2026-12-23. Agreed with the user. Not built yet (Phase 57.1)._

One Workspace holds the Tickets of many projects, and Ghosts need to know where to work. A Ticket gets an optional frontmatter key `repo`. A Ticket without it takes the nearest parent's.

The value is a name, not a path: the Workspace may be synced between PCs, where paths differ. Settings map the name to a folder on each PC (`[[repos]]`). A path is accepted for a repository that has no name yet.

- `format_version` stays 1. Older versions keep the key as an unknown one.
- The label `agent-ready` is an ordinary label. That the user allowed the work is kept in local app data, not in the Ticket, because agents can write Tickets.

## Considered Options

- **One Workspace per project**: rejected by the user; Tickets and todos are shared.
- **The folder of the Session that made the Ticket**: rejected; it is often not where the work is.
