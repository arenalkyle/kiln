# ADR-0029: A finished Ghost tree saves its result page in the Workspace

Status: accepted (2026-12-25), built in SP-44. Adds to ADR-0027.

## Decision

- With the `tree_pages` setting on (off by default), Kiln writes one `.kiln/pages/<ticket>-<card id>.html` per finished Ghost tree.
- The page is one self-contained file with the pictures embedded.
- It is written once. A deleted page is not written again.
