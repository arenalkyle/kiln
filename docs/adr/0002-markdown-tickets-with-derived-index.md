# Tickets are markdown files; the database is a derived index

Tickets are stored one markdown file per Ticket in the Workspace, with a SQLite index Kiln can rebuild from the files at any time. We borrowed beads' ticket model (dependencies, Ready list, agent-first CLI with JSON output) but not its storage: beads keeps Dolt as the source of truth. Files stay human-readable, git-diffable and hand-editable, and the index gives fast queries without becoming a second source of truth.
