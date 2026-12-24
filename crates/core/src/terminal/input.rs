//! The pty's input. Every write to a terminal goes through one [`PtyInput`], so that a large
//! paste can leave on its own thread without anything else getting in front of it or into it.

use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Weak, mpsc};

use parking_lot::Mutex;

/// A longer write does not happen on the caller's thread.
const DIRECT_MAX: usize = 16 * 1024;
/// The most bytes per write from the thread.
const CHUNK: usize = 4 * 1024;

type Pty = Box<dyn Write + Send>;

pub(crate) struct PtyInput(Arc<Mutex<State>>);

struct State {
    /// `None` while the thread has it: it is writing, and new input waits in `queue`.
    pty: Option<Pty>,
    queue: VecDeque<Slot>,
}

enum Slot {
    Bytes(Vec<u8>),
    /// A place kept for input that is not there yet (see [`InputHold`]).
    Later(mpsc::Receiver<Vec<u8>>),
}

/// The way to a [`PtyInput`] that does not keep its pty open.
pub(crate) struct WeakInput(Weak<Mutex<State>>);

/// A kept place in the input. Dropped without [`Self::fill`], it is skipped.
pub(crate) struct InputHold(mpsc::Sender<Vec<u8>>);

impl InputHold {
    /// At `let _ = self.0.send(bytes);`: The receiver is gone only when the program is.
    pub(crate) fn fill(self, bytes: Vec<u8>) {
        let _ = self.0.send(bytes);
    }
}

impl WeakInput {
    /// Everything written from now on waits for the returned place.
    pub(crate) fn hold(&self) -> Option<InputHold> {
        let shared = self.0.upgrade()?;
        let (fill, later) = mpsc::channel();
        push(&shared, &mut shared.lock(), Slot::Later(later)).ok()?;
        Some(InputHold(fill))
    }
}

impl PtyInput {
    pub(crate) fn new(pty: Pty) -> Self {
        Self(Arc::new(Mutex::new(State {
            pty: Some(pty),
            queue: VecDeque::new(),
        })))
    }

    pub(crate) fn downgrade(&self) -> WeakInput {
        WeakInput(Arc::downgrade(&self.0))
    }
}

/// Queues `slot`, starting the thread that writes the queue unless it runs already.
///
/// At `let (hand_over, handed) = mpsc::channel();`: Started before it gets the pty, so that a
/// failed start does not lose it.
///
/// At `let _ = hand_over.send(pty);`: The thread waits for exactly this.
fn push(shared: &Arc<Mutex<State>>, state: &mut State, slot: Slot) -> io::Result<()> {
    if state.pty.is_none() {
        state.queue.push_back(slot);
        return Ok(());
    }
    let (hand_over, handed) = mpsc::channel();
    let shared = Arc::clone(shared);
    std::thread::Builder::new()
        .name("pty-input".into())
        .spawn(move || {
            if let Ok(pty) = handed.recv() {
                drain(&shared, pty);
            }
        })?;
    state.queue.push_back(slot);
    if let Some(pty) = state.pty.take() {
        let _ = hand_over.send(pty);
    }
    Ok(())
}

impl Write for PtyInput {
    /// Takes all of `buf`. Waits for the program only when `buf` is short and nothing is queued.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut state = self.0.lock();
        match state.pty.as_mut() {
            Some(pty) if buf.len() <= DIRECT_MAX => {
                pty.write_all(buf)?;
                pty.flush()?;
            }
            _ => push(&self.0, &mut state, Slot::Bytes(buf.to_vec()))?,
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Writes the queue in order, then gives the pty back.
///
/// At `shared.lock().queue.clear();`: The program is gone, and what was typed for it goes with it.
fn drain(shared: &Mutex<State>, mut pty: Pty) {
    loop {
        let next = {
            let mut state = shared.lock();
            let Some(next) = state.queue.pop_front() else {
                state.pty = Some(pty);
                return;
            };
            next
        };
        let next = match next {
            Slot::Bytes(bytes) => bytes,
            Slot::Later(later) => later.recv().unwrap_or_default(),
        };
        let mut rest = next.as_slice();
        while !rest.is_empty() {
            let (chunk, after) = rest.split_at(chunk_len(rest));
            if pty.write_all(chunk).and_then(|()| pty.flush()).is_err() {
                shared.lock().queue.clear();
                break;
            }
            rest = after;
        }
    }
}

/// At most [`CHUNK`] bytes of UTF-8 that end with a whole character.
///
/// At `(1..=CHUNK)`: A byte of the form 10xxxxxx continues a character.
fn chunk_len(bytes: &[u8]) -> usize {
    if bytes.len() <= CHUNK {
        return bytes.len();
    }
    (1..=CHUNK)
        .rev()
        .find(|&at| bytes[at] & 0xC0 != 0x80)
        .unwrap_or(CHUNK)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::time::Duration;

    use super::*;

    const WAIT: Duration = Duration::from_secs(10);

    /// A pty nobody reads until `open` gets a message.
    struct Stuck {
        open: Option<mpsc::Receiver<()>>,
        got: mpsc::Sender<Vec<u8>>,
    }

    impl Write for Stuck {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if let Some(open) = self.open.take() {
                open.recv_timeout(WAIT).map_err(io::Error::other)?;
            }
            self.got.send(buf.to_vec()).map_err(io::Error::other)?;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// At `let paste = format!("a{}", …`: One byte of padding, so that the chunk limit falls inside
    /// a character.
    #[test]
    fn a_large_write_leaves_the_caller_and_keeps_its_place() {
        let (open, opened) = mpsc::channel();
        let (got, written) = mpsc::channel();
        let mut input = PtyInput::new(Box::new(Stuck {
            open: Some(opened),
            got,
        }));
        let paste = format!("a{}", "漢".repeat(DIRECT_MAX));
        input.write_all(paste.as_bytes()).unwrap();
        input.write_all(b"typed").unwrap();
        assert!(written.try_recv().is_err(), "nothing was read yet");
        open.send(()).unwrap();

        let mut all = String::new();
        while !all.ends_with("typed") {
            let chunk = written.recv_timeout(WAIT).unwrap();
            assert!(chunk.len() <= CHUNK);
            all.push_str(std::str::from_utf8(&chunk).expect("a chunk cut inside a character"));
        }
        assert_eq!(all, format!("{paste}typed"));
    }

    #[test]
    fn a_held_place_keeps_later_typing_behind_it() {
        let (got, written) = mpsc::channel();
        let mut input = PtyInput::new(Box::new(Stuck { open: None, got }));
        let hold = input.downgrade().hold().unwrap();
        let dropped = input.downgrade().hold().unwrap();
        input.write_all(b"typed").unwrap();
        drop(dropped);
        assert!(written.try_recv().is_err());
        hold.fill(b"path ".to_vec());
        assert_eq!(written.recv_timeout(WAIT).unwrap(), b"path ");
        assert_eq!(written.recv_timeout(WAIT).unwrap(), b"typed");
    }

    #[test]
    fn after_the_queue_is_empty_short_writes_are_direct_again() {
        let (got, written) = mpsc::channel();
        let mut input = PtyInput::new(Box::new(Stuck { open: None, got }));
        input.write_all(&vec![b'x'; DIRECT_MAX + 1]).unwrap();
        let mut len = 0;
        while len <= DIRECT_MAX {
            len += written.recv_timeout(WAIT).unwrap().len();
        }
        while input.0.lock().pty.is_none() {
            std::thread::yield_now();
        }
        input.write_all(b"y").unwrap();
        assert_eq!(written.try_recv().unwrap(), b"y");
    }
}
