//! `kiln-hook`: Claude Code hook. Never blocks, never fails, always exits 0.
//! Nothing is recorded yet; it only drains stdin within a bounded time.

use std::io::Read;
use std::panic;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

/// Upper bound on how long we wait for stdin.
const READ_BUDGET: Duration = Duration::from_secs(2);
/// Upper bound on bytes read.
const MAX_INPUT: u64 = 4 * 1024 * 1024;

fn read_stdin() -> Vec<u8> {
    let (tx, rx) = mpsc::channel();
    // Detached: if stdin never closes we give up and exit without joining.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin()
            .lock()
            .take(MAX_INPUT)
            .read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx.recv_timeout(READ_BUDGET).unwrap_or_default()
}

fn main() -> ExitCode {
    panic::set_hook(Box::new(|_| {}));
    let _ = panic::catch_unwind(|| {
        let _input = read_stdin();
        // Event recording arrives in a later phase.
    });
    ExitCode::SUCCESS
}
