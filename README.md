# Kiln

A desktop app for agentic work on Windows, macOS and Linux. CLI agents run in Kiln's terminals, and Kiln shows what they did and what needs your call. Tickets are markdown files in a folder you choose (the Workspace).

**Status: early (version 0.0.0).** No release has been published. There is no app icon and no LICENSE file yet.

## Install

Installers are built by the `package` GitHub Actions workflow (run artifacts, or a draft release made by hand). **They are not code signed**, so your OS warns you.

| OS | File | Install |
| --- | --- | --- |
| Windows x64 | `kiln-0.0.0-windows-x64-setup.exe` | Per user, no administrator rights. SmartScreen shows "Windows protected your PC": **More info**, then **Run anyway**. |
| macOS (Apple Silicon) | `kiln-0.0.0-macos-arm64.dmg` | Drag Kiln to Applications, then see below. |
| Linux x86-64 | `kiln-0.0.0-linux-amd64.deb` or `.tar.gz` | `sudo apt install ./kiln-0.0.0-linux-amd64.deb`. The archive needs the libraries the `.deb` depends on; keep its files together. Built on Ubuntu 24.04. |

### macOS: opening the unsigned app

macOS blocks the downloaded app ("cannot verify the developer" or "is damaged"). Either try to open it once, then go to **System Settings > Privacy & Security** and choose **Open Anyway**, or remove the download mark:

```bash
xattr -dr com.apple.quarantine /Applications/Kiln.app
```

## You also need

- `git`, for snapshots and diffs.
- A CLI agent on your `PATH`; the default is [Claude Code](https://claude.com/claude-code) (`claude`). Session tracking (hooks, cards, header state) works with Claude Code.
- Windows: the WebView2 runtime (HTML Working Docs).

## First run

Start Kiln and either **Open existing Workspace** or **Create new Workspace**. Opening a folder that is not a Workspace offers to make it one; your files are left untouched. Then add a Ticket in the sidebar and choose **Start Session**.

See the [user guide](docs/USER_GUIDE.md), the [CLI reference](docs/CLI.md) and the [file formats](docs/FORMATS.md).

## Build from source

The Rust version is pinned in `rust-toolchain.toml`. On Linux, install the packages listed in `.github/workflows/package.yml` first.

```bash
cargo build --release -p kiln-app -p kiln-cli -p kiln-hook
cargo run -p kiln-app
```

The app looks for `kiln-hook` and `kiln` beside its own binary.

## Contributing

See [GLOSSARY.md](GLOSSARY.md), [docs/PLAN.md](docs/PLAN.md), [docs/PHASES.md](docs/PHASES.md) and [docs/adr/](docs/adr/). Current state: [STATUS.md](STATUS.md). Progress artifact: <https://claude.ai/artifact/AY7RkVyYG3LSpHb2KkwbHG>.

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
