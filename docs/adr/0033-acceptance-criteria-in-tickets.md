# ADR-0033: Acceptance criteria are checkboxes under a heading in the Ticket

Status: proposed, awaits the owner's approval (2026-12-29)

## Context

The owner plans with a parent Ticket (the plan), sub-Tickets (the phases) and acceptance criteria (the sub-phases). `parent` already links Tickets. Nothing says where criteria live, so Kiln cannot count or tick them.

## Decision

- The task lines under the heading "Acceptance criteria" in a Ticket's body, any level and case, up to the next heading of the same or a higher level, are its criteria. Other task lines are not.
- `kiln ac <id> <n> [--undo]` and a click in the app change only the one character between the brackets. With several such headings, `n` counts through all of them in file order.
- No frontmatter key is added. A Ticket without the heading has no criteria.
- `GLOSSARY.md` calls the parent a plan, a sub-Ticket a phase and a criterion a sub-phase.

## Considered options

- **A frontmatter list**: rejected; the text would be duplicated and is hard to read in other editors.
- **Every task line in the body counts**: rejected; notes and other lists would change the count.

## Consequences

- Existing Tickets keep working. A list under that heading starts to count.
