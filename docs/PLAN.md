# Kiln: plan

Kiln is a lightweight desktop app for agentic work. CLI agents (Claude Code first) run in Kiln's terminals, a Ticket being an optional link. Kiln shows what they did (diffs, file activity, results) and surfaces only what needs your call (Decision cards). Successor to the kyle-hub Obsidian plugin: a full rewrite, borrowing ideas, not code. Terms: [GLOSSARY.md](../GLOSSARY.md). Decisions: [adr/](adr/). Phases: [PHASES.md](PHASES.md).

## Goals

- Fast and light: native Rust, low memory, GPU UI. Terminals are the main surface.
- Perfect terminal scrolling, including Claude Code's own TUI; terminal tabs detach to windows and re-dock without losing state.
- Windows, macOS, Linux. Distributable to others: nothing personal in source, everything user-specific in Settings.
- Markdown files are the source of truth (ADR-0002).

## Architecture (ADR-0001)

Cargo workspace:

| Crate | Role |
|---|---|
| `core` | Domain (Tickets, Sessions, Cards), Workspace store, SQLite index, event log, git snapshots/diffs, terminal service (`portable-pty` + `alacritty_terminal` emulator state). No UI. |
| `app` | GPUI desktop app (`gpui` + `gpui-component`); renders `core` terminals. `wry`/`tao` webview only for HTML, in a helper process of the same binary (ADR-0003). |
| `cli` | `kiln` CLI for agents and scripts; `--json` on every read command. |
| `hook` | Claude Code hook binary. Records events; must never block or fail the agent. |

Ptys live in `core`, not in windows: a window is a view onto a terminal, so detaching and re-docking can't break it.

## Data

- **Workspace** (chosen in Settings): `tickets/<id>.md`, `tickets/<id>/doc.md|html` (Working Doc), `external/<ID>.md` (External ticket stubs), `scripts/`, `conventions/`, `brain/`, `.kiln/` (config, ID counter, lock).
- **Local app data** (OS-standard dir, outside the Workspace): SQLite index (rebuildable), session event log, snapshots metadata, settings.
- Ticket file: frontmatter `id, title, state, priority?, labels, blocks, parent, discovered_from, created, updated, closed?` + body + short comments. Unknown keys and body preserved on write (round-trip safe). Legacy states mapped on read, never rewritten.

## Key behaviours

- **Ticket IDs**: `<prefix>-<n>`, prefix per Workspace (existing `TIX` continues). Children `<id>.<n>`. Duplicate IDs after a git sync are renumbered and references rewritten.
- **Ready**: Not Started and no unfinished `blocks`. Done stays visible 30 days (configurable), then hidden, never deleted.
- **Sessions**: any numbered terminal, Claude or shell ([ADR-0010](adr/0010-sessions-are-numbered-terminals.md)). An agent Session is bound to a Ticket, an External ticket (`UX-692` detected from first prompt or branch, prefixes + URL templates in Settings, no sync), or Scratch. Drift → Decision card, never blocked. Primer injected at SessionStart.
- **Git** ([ADR-0005](adr/0005-git-snapshots.md)): Kiln makes no worktrees; a user's own worktree is an ordinary repository path. Session diff = start snapshot → end snapshot, each a commit of the working tree (untracked files included) built from a temporary index, kept alive by `refs/kiln/sessions/<id>/start|end`; the user's index, stash and `HEAD` are never touched. Whole-Ticket diff per repository. Empty diffs are normal.
- **Cards**: Decision cards only for real calls. Session result Info cards off by default, toggle per Ticket; sub-agents never get cards. Results can be attached to the Working Doc.
- **Review**: manual; runs Codex CLI or Copilot CLI in a background terminal with a fixed prompt and JSON output; findings → Decision cards; accepted ones are sent to the working agent.
- **Catch-up brief**: everything since last viewed, ≤ ~7 cards, grouped by theme, decisions and failures first. Facts first (ADR-style deterministic), short `claude -p` summary. Optional end-of-day variant.
- **Scripts**: long or repeated command paths detected at session end → Decision card → saved to `scripts/` with machine tag, listed in a generated skill.
- **Playwright**: Kiln launches Chromium with a debug port, points the agent's Playwright MCP at it (`--cdp-endpoint`), streams CDP screencast into a panel you can take over; headed fallback.
- **UI**: split panes + tabs (splits are not restored after quit); header chips per running Session's Ticket (Working Doc, repo/worktree/branch); thin horizontal Ticker (running sessions, usage, blocked calls, card badges); light markdown viewer with in-place light edits and "open in editor".

## Out of scope (for now)

Brain retrieval, ticket compaction, code signing and auto-update, non-Claude agent adapters (seam only), Linear or any tracker sync, assignees, command-center page, backdrop, retro.
