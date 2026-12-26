# ADR-0028: Ghosts load the user's setup and may take a whole tree

Status: accepted (2026-12-25), not built yet. Changes ADR-0021 and Phases 57.2 and 58.1.

## Decision

- A Ghost step loads the user, project and local setting sources: personal hooks, skills, plugins, agents and CLAUDE.md.
- A repository with committed Claude hooks is no longer refused.
- The user's `agent-ready` on a parent covers every Ticket below it, also those agents add in that tree. A Ticket an agent moves in from outside asks first.
- Auto mode stays, and permissions are never skipped.

## Consequences

- The first request grows from about 14,500 to 22,500 tokens (measured in Phase 57.2).
- Known limit, accepted by the user: a hook runs outside auto mode's checks, so a Ghost could edit a script that a hook then runs. A run that changes a hook or a `.claude` settings file says so on its card.
- A personal hook that rewrites commands can make auto mode refuse them.
- An agent can widen its own work inside an allowed tree. The limits per step and per run, and the review, stay.
