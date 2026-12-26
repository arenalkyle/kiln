# ADR-0030: Changes to the app-model crate

Status: accepted (2026-12-26)

## Context

ADR-0026 adds `kiln-app-model`. Planning the move showed that `cards_model` needs `result_view`, that two listed modules need third-party libraries, and that the 10 s gate measures an app rebuild the move does not shorten.

## Decision

This changes three points of ADR-0026. The rest stands.

- The first batch is eleven modules: the nine listed there, `result_view` and `wide_view`.
- `kiln-core` is the only Kiln crate it depends on. Third-party libraries are allowed, except `gpui`, `wry` and `tao`.
- The gate is the time from a model edit to its test result, before and after the first batch. If it at least halves, `ticker_model`, `terminal_header` and `writes` move too. If not, no more modules move and the moved ones stay.

## Consequences

- The before time is recorded before any module moves.
- The phone code stays in `app`.
