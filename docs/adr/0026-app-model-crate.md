# ADR-0026: A gpui-free crate for the app's view models

Status: proposed

Put off on 2026-12-25: about 6% of the app and no CI gain. Still proposed.

## Context

`app` is one binary crate of about 72k lines, so an edit anywhere in it rebuilds it. ADR-0001 sets the crates `core`, `app`, `cli` and `hook`. Some `app` modules only shape data for a view and never use `gpui`. Most of the rest refer to each other: 37 modules form one dependency cycle. Measurements are in `docs/CI-SPEED.md`.

## Decision

Add the crate `app-model` (`kiln-app-model`), a library. It holds view models: the `cards`, `tickets`, `ghosts`, `status_bar` and `warnings` models, `panel_sides`, `chips`, `diff_poll` and `console`.

- It depends on `core` only, never on `gpui`, `wry` or `tao`.
- Only `app` depends on it. `core`, `cli` and `hook` do not.
- A module moves when everything it refers to is in `core` or in this crate.

This adds a crate to ADR-0001 and changes nothing else in it. The gpui side of `app` is not split here; that needs its own ADR.

## Consequences

- These models and their tests build without `gpui`.
- Items `app` uses become `pub`.
- The gain is small (about 4k lines, 6% of `app`) and local; CI time does not change. If phase 67.2 measures under 10 s saved, no more modules move.
- The crate list in `CLAUDE.md` and `ARCHITECTURE.md`, and the dependency-direction test, gain the crate.
- Branches that edit the moved files must be merged first.
