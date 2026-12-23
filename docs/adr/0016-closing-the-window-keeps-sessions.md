# Closing the window keeps running Sessions

_2026-12-23. Decided by the planning agent; the user asked for the behaviour ([next-round.md](../next-round.md), P2.5) and delegated the open questions. Not built yet._

Closing Kiln's last window while a terminal is still working no longer ends it. The Kiln process stays, without a window, and starting Kiln again shows the window with the same live terminals.

- Terminals stay in `core`'s terminal service, in the app process. Windows are already only views onto it, so nothing moves between processes.
- "Working" is a running agent, or a shell with a running child process. With none of these, closing the window quits as today.
- On closing, a desktop notification says how many Sessions still run and that starting Kiln brings them back. **Quit** (menu and shortcut) still ends everything, and says so first when something is running.
- Kiln becomes single-instance per data folder: a second start asks the first to show its window and exits. That needs a small local channel between the two, which is the main new part.
- A crash, a reboot, a log-out, an update or Quit still ends the terminals. Bringing those back is [ADR-0017](0017-restore-last-sessions.md).

## Considered Options

- **A separate host process that owns the terminals** (what P2.5 assumed): it would also survive a crash or an update of the app. Rejected for now: the emulator state, scrollback, input and resize would all need a protocol with its own versions, on three systems, to cover cases that restore covers well enough. Nothing here blocks it later.
- **tmux or a similar tool**: rejected; not available on Windows, and a second terminal emulator in the middle.
- **Keep ending the work**: rejected; the user asked for the opposite.

## Consequences

- A windowless Kiln uses memory until its Sessions end; when the last one stops working it saves its state and quits.
- To verify when building: that GPUI 0.3.0 keeps running without a window on all three systems, and that the usage, delivery and alert polls go on.
- Restore and this are independent and can be built in either order: restore reads a file, and only offers what no living Kiln process owns.
