<img src="assets/icons/hicolor/128x128/apps/kiln.png" width="72" alt="">

# Kiln - An Agentic Harness

**Agents do the work. You make the calls.**

Kiln is a desktop app for running several [Claude Code](https://claude.com/claude-code) sessions side by side, on Windows, macOS and Linux. It shows what each one changed, what it is using, and when it needs you. Built in Rust with GPUI. Your data stays in plain markdown on your machine.

[See what it looks like](docs/overview.html) · [User guide](docs/USER_GUIDE.md) · [CLI](docs/CLI.md)

![Two repositories' changes beside a Claude session](docs/screenshots/diff-sidebar-macos.png)

> **Early days (version 0.0.0).** Download the first release from [Releases](https://github.com/arenalkyle/kiln/releases), or build it from source.

## What you get

- **One list of tabs.** Claude sessions, shells and files on the left. Drag one onto a pane to split, or out of the window.
- **It calls you.** A sound when Claude needs permission. After 50 idle minutes a session gets a quiet clock mark, with a notification and a sound. All of it can be changed or turned off.
- **Usage at a glance.** Context, 5-hour and 7-day limits with reset times, estimated cost, and how long the prompt cache still lasts.
- **What changed.** A diff for every git repository your sessions work in. Codex or Copilot can review it, and each finding becomes a card you accept or dismiss.
- **A todo list.** Ordered by priority, drag to reorder, and send an item to Claude when you are ready. It is a plain `todo.md`.
- **Tickets, if you want them.** Off by default. Each is a markdown file with its own sessions and working document.
- **Normal keys.** `Ctrl+C` and `Ctrl+V` copy and paste, `Shift+Enter` starts a new line, and Claude sessions have a real scrollbar.

| Todo | Cards |
| --- | --- |
| ![Todo list in three priority groups](docs/screenshots/todo-macos.png) | ![Decision cards waiting for an answer](docs/screenshots/cards-panel-macos.png) |

## Install

Download the file for your system from [Releases](https://github.com/arenalkyle/kiln/releases). The `package` GitHub Actions workflow builds them. **The Windows files are not code signed yet and the macOS app is not notarized**, so your OS (and Chrome, on Windows) warns you. Signing for Windows is being set up: see [Code signing policy](#code-signing-policy).

| OS | File | Install |
| --- | --- | --- |
| Windows x64 | `kiln-0.0.0-windows-x64-setup.exe` | Per user, no administrator rights. SmartScreen shows "Windows protected your PC": **More info**, then **Run anyway**. |
| macOS (Apple Silicon) | `kiln-0.0.0-macos-arm64.dmg` | Drag Kiln to Applications, then see below. |
| Linux x86-64 | `kiln-0.0.0-linux-amd64.deb` or `.tar.gz` | `sudo apt install ./kiln-0.0.0-linux-amd64.deb`. The archive needs the libraries the `.deb` depends on; keep its files together. Built on Ubuntu 24.04. |

### macOS: opening the app the first time

macOS blocks the downloaded app because it is not notarized ("cannot verify" the developer). Either try to open it once, then go to **System Settings > Privacy & Security** and choose **Open Anyway**, or remove the download mark:

```bash
xattr -dr com.apple.quarantine /Applications/Kiln.app
```

## You also need

- `git`, for snapshots and diffs.
- A CLI agent on your `PATH`; the default is [Claude Code](https://claude.com/claude-code) (`claude`). Session tracking (hooks, cards, header state) works with Claude Code.
- Windows: the WebView2 runtime (HTML Working Docs).

## First run

1. Start Kiln and choose **Open existing Workspace** or **Create new Workspace**. A Workspace is a folder for Kiln's markdown files. Opening a folder that is not one offers to make it one; your files are left untouched.
2. Press the spark at the top left to start Claude, or the prompt beside it for a plain shell. Right-click either to choose the folder.
3. Open **Settings** at the top right for sounds, alerts, Tickets and the reviewer.

## Your data

The Workspace holds the real files: `todo.md`, `tickets/`, `scripts/`, `conventions/`, `brain/` and `.kiln/`. Kiln's index is rebuilt from them. Kiln passes its hooks to each Claude session and does not edit your Claude configuration. Formats: [docs/FORMATS.md](docs/FORMATS.md).

## Build from source

The Rust version is pinned in `rust-toolchain.toml`. On Linux, install the packages listed in `.github/workflows/package.yml` first.

```bash
cargo build --release -p kiln-app -p kiln-cli -p kiln-hook
cargo run -p kiln-app
```

On macOS, start it with `bash packaging/macos/dev.sh` instead of `cargo run`: it builds and opens a `Kiln.app`, which macOS needs for notifications and to remember permissions.

The app looks for `kiln-hook` and `kiln` beside its own binary.

## Code signing policy

This applies to Windows releases once the project is accepted; until then they are unsigned.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers, reviewers and approvers: [arenalkyle](https://github.com/arenalkyle)
- Privacy: this program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. The agents you start in Kiln (such as Claude Code), `gh`, web pages you open and phone notifications you turn on use the network under their own terms.

How it works: [docs/SIGNING.md](docs/SIGNING.md).

## Contributing

See [GLOSSARY.md](GLOSSARY.md), [docs/PLAN.md](docs/PLAN.md), [docs/PHASES.md](docs/PHASES.md) and [docs/adr/](docs/adr/). Current state: [STATUS.md](STATUS.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
