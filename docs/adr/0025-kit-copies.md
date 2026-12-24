# ADR-0025: The user's copies of Kit files live in the Workspace

Status: accepted (Phase 56.1)

## Context

Kiln passes a small Claude Code plugin, the Kit, to the Sessions it starts. The user may change its agents, and the change should travel with the Workspace.

## Decision

`<Workspace>/.kiln/kit/agents/<name>.md` replaces Kiln's agent file of that name. Kiln never writes or deletes it. The plugin's manifest cannot be replaced, since a manifest can name hooks and MCP servers that would then run from a Workspace file.

## Consequences

A copy stays as it is after an update; a card says that Kiln's file changed. Whoever can write to the Workspace can change what these agents are told.
