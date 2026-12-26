# Kiln: agent guide

Kiln is a lightweight Rust + GPUI desktop app for agentic work: CLI agents run in Kiln's terminals, one Session per Ticket, and Kiln shows what they did and what needs the user's call. It is a rewrite of the kyle-hub Obsidian plugin, borrowing ideas, not code. Before changing architecture, read `GLOSSARY.md`, `docs/PLAN.md`, `docs/PHASES.md` and `docs/adr/`. Use glossary terms and avoid their _Avoid_ lists. Do not re-open settled ADRs; propose a new ADR instead. Current state: `STATUS.md`.

Read `docs/ARCHITECTURE.md` (code map) before searching the code, and update it when you move or rename something it names.

## Crates and dependencies (ADR-0001, PLAN Architecture)

- `core`: domain (Tickets, Sessions, Cards), Workspace store, SQLite index, event log, git snapshots/diffs, terminal service. No UI, no `gpui`.
- `app`: GPUI desktop UI (`gpui`, `gpui-component`). Renders terminals; owns no terminal state.
- `app-model` (package `kiln-app-model`): pure models. `core` is its only Kiln dependency; never `gpui`, `wry` or `tao`. Only `app` depends on it.
- `cli`: `kiln` binary for agents and scripts. Every read command takes `--json`.
- `hook`: Claude Code hook binary. Never blocks, never fails, always exits 0, bounded run time, no network. Keep it small: no `gpui`, no heavy deps.
- Dependency direction: `app`, `cli`, `hook` depend on `core`; `app` also depends on `app-model`, which depends on `core`. `core` depends on none of them. No dependencies between `app`, `cli` and `hook`.
- Terminals (pty + `alacritty_terminal` emulator state, incl. scrollback) live in `core`'s terminal service; windows are views onto them. Never tie a terminal's lifetime to a window.
- `wry`/`tao` run only in the HTML helper process (same binary, ADR-0003), never embedded in a tab.

## Data (ADR-0002, PLAN Data)

- Markdown files are the source of truth. The SQLite index is derived and rebuildable. Never store anything only in the index or in local app data.
- Ticket writes are round-trip safe: preserve unknown frontmatter keys and body content. Map legacy states on read; never rewrite them.
- Workspace (chosen in Settings) holds tickets, scripts, conventions, brain and `.kiln/`. Local app data (OS-standard dir) holds the index, event log, snapshot metadata and settings.
- Nothing personal in source. Every user-specific value comes from Settings.
- Workspace file-format changes (tickets, `.kiln/`, Working Docs, scripts) need an ADR first. Local app data formats (settings, layouts, index, event log) are versioned, keep reading older versions, and are documented in `docs/FORMATS.md`.

## UI

- All new and changed UI follows the user's motion and interaction decisions in `docs/UI.md`. Read it before touching `app` views.

## Platform

- Windows, macOS and Linux are all first-class. Keep `cfg` branches small and unit-tested.
- `gpui_platform` must enable the `x11` and `wayland` features (ADR-0003). Without them GPUI silently runs headless.
- Toolchain pinned to Rust 1.100.1; `gpui` and `gpui_platform` pinned to 0.3.0. Bumps are deliberate, one per commit, never mixed with feature work.

## Commands (workspace root; workspace created in 2.1)

- `cargo build --workspace`
- `cargo nextest run --workspace` (install: `cargo install --locked cargo-nextest`; hung tests are killed, no retries, `.config/nextest.toml`); doctests, which nextest skips: `cargo test --workspace --doc`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo fmt --all --check`
- GUI smoke: run the app with `--smoke` (all scenarios, in parallel processes; `--smoke-scenario <name>` for one, `crates/app/src/smoke/`). CI matrix (windows, macos, ubuntu) must be green.
- `spike/` is a standalone throwaway reference crate, excluded from the workspace. Do not add it to workspace members or depend on it.
- Never keep build output. After local verification, and before a worktree is finished with, run `cargo clean` (plus `cargo clean --manifest-path spike/Cargo.toml` if the spike was built) in that checkout; then `git worktree remove <path>` once its commits are on origin. Sub-agent prompts include this rule.

## Testing

- Test pure logic without a window or GPU. `core` and `cli` never import `gpui`.
- Tests never touch the real user Settings or app-data dirs. Override via env vars or temp dirs.
- Tests that need a browser or a CLI agent skip cleanly, with a message, when it is absent.

## Dependencies

- Prefer crates already named in PLAN.md and the spike: `gpui`, `gpui-component`, `gpui_platform`, `alacritty_terminal`, `portable-pty`, `wry`, `tao`, `flume`.
- Any unusual or heavy dependency needs a stated reason in the commit message or PR body.

## Planning

- Plans go in `docs/plans/`, decisions in the plan folder, ADRs in `docs/adr/` with the next free number.
- One worktree and one local commit per sub-plan, merged into one run branch. One draft pull request to `main` per plan, which only the owner merges.
- Sonnet builds and reviews, Haiku does small contained work, the session model plans.
- Every brief asks for the Issues block: what blocked or slowed, CI and build ideas, what was hard to find, what was rebuilt by hand. A report without it is sent back. What is reported twice becomes work in the same plan.
- Token rules: "Agent loop" in `docs/phases/README.md`.

## `continue plan`

When the user says `continue plan`, that is the go to implement and to spawn sub-agents. The main session only directs, as in the `dictator` skill, which wins on any conflict: it never writes or edits files, runs shell commands (`cd` included), commits, pushes, merges or checks anything. Sub-agents do all of that, and it validates each report through a different sub-agent, never itself.

1. Read the state: "Running continue plan" in `docs/phases/README.md`, step 1.
2. Mark it in progress: step 2 there.
3. Build and review: step 3 there.
4. After each, the `reviewer` (never the builder) starts the targeted tests in the background and reads the risky code while they run. Local cargo runs at BelowNormal priority with about 4 jobs; GUI smoke runs only in CI. Never hide a flaky test with retries.
5. One `ci/` run branch and one draft pull request to `main` per run; sub-agents merge sub-phases into it locally and push in batches, and a different sub-agent checks each result. CI runs on the pull request; mark it ready when Windows, macOS and Linux all pass. Never push `main`.
6. Mark it done and go on: step 6 there.

Stop and ask: to pick the logo (16.2); to show screenshots after the 16.2 restyle; when a "Check first" item fails without a fallback or a decision is missing; before a release, installing anything that needs an account or money, or leaving GPUI.

## Workflow

- One sub-phase at a time: `docs/PHASES.md` N.1 / N.2.
- Checks by role: "Agent loop" in `docs/phases/README.md`.
- Write no code comments; say why in your reply. Still allowed: doc comments, licence headers, `SAFETY:` notes, reasons on lint exceptions, and lines a tool reads (a comment that keeps a clippy lint quiet counts).
- Conventional commits, e.g. `feat(core): ...`, `fix(app): ...`, `chore(deps): ...`.
- `STATUS.md` is current state only: overwrite in place, keep a last-updated date, no changelog.
- `docs/overview.html` (open it in a browser, no server) shows what Kiln is and looks like, drawn with the app's own colours and icons. No progress or plan in it: that is `STATUS.md`. Update it when the look or the features change. Do not publish it as an artifact.
- Manual checks (trackpad feel, Claude Code TUI, IME/CJK, emoji width) go in `MANUAL-CHECKS.md`.
