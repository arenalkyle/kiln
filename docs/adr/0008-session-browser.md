# A headless browser per Session, shared with the agent's Playwright over CDP

When Settings `playwright_mcp_command` is set and the agent is Claude Code, Kiln launches an installed Chrome, Edge or Chromium (`KILN_CHROME` overrides; nothing is downloaded) before the agent, and passes `--mcp-config <file>` with a `playwright` server that runs that command plus `--cdp-endpoint http://127.0.0.1:<port>`. The user's global Claude config is never edited; inside a Kiln Session a `playwright` server of this file takes the place of one with the same name. If the browser cannot start, the Session starts without it and a notice says why. The setting is off by default: it costs a browser per Session, and the usual command (`npx`) fetches a package.

The browser is headless (the Session panel shows it, below), has a throwaway profile in local app data, and listens on a port it picks itself, on loopback only. It is killed with its process tree when the Session's terminal exits. To cover Kiln quitting or crashing, a watchdog shell per browser waits on a pipe from Kiln and kills the tree when the pipe closes.

The debug port has no authentication: any process on the machine that finds it can drive the browser. That is acceptable because the profile holds nothing of the user's; web pages cannot connect, since Kiln does not pass `--remote-allow-origins`.

The panel (12.2) is a CDP screencast over the browser's own WebSocket, drawn by GPUI; Kiln embeds no webview. It follows the newest page. Input is forwarded only after "Take over", and keys only while the panel has focus. The screencast stops when the panel closes, is paused while its tab is hidden, and ends with the Session. If a headless browser does not start, Kiln starts the same one with a window (the headed fallback) and says so; the panel works either way.

## Considered Options

- **Let Playwright MCP launch its own browser**: Kiln could not show or take over that page.
- **`--remote-debugging-pipe`**: the browser would die with Kiln by itself, but Playwright MCP connects to a TCP endpoint.
- **Windows job objects and Linux `PR_SET_PDEATHSIG`**: need `unsafe` or new crates, and macOS has neither. The watchdog is one mechanism for all three.
