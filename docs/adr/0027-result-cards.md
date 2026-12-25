# ADR-0027: Result cards carry structured content, and decisions can pass

Status: accepted (2026-12-25), not built yet

## Context

A card for finished work holds the agent's last message as text (`core/src/result.rs`). The owner wants added, removed, notes, pictures and parts, one card per piece of work. Open decisions never leave the inbox, even when their Session has ended.

## Decision

- A card may carry a `result` record: headline, outcome, added, removed, changed, up to three measured numbers, notes, pictures (single or before and after) and parts. A part names a Ticket or a label and has the same fields without parts.
- Kiln adds Ticket, cost with the date of the price list, tokens, time, diff and checks when the card settles. They are frozen in the card. The agent cannot set them.
- An agent hands it in with `kiln result --file <json>`. A result joins the open card of the lowest Ticket that contains both.
- Pictures are copied beside the card in the Workspace, so the card outlives the file.
- A decision card gets the state `passed`, with the answer the agent went with and the reason: Session ended or Ticket closed.
- Older versions show a result card as its headline and text, and a passed decision as resolved.

## Consequences

- The card format in `docs/FORMATS.md` gains optional keys; its version rises only if an older version would misread them.
- Pictures make the Workspace larger; a size limit per picture and card is set while planning.
- The live view keeps the name "Session card"; the glossary gains "Result card".
