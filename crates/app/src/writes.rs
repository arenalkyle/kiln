//! Ticket and card writes off the UI thread: one at a time, in the order asked, so a later
//! write never lands before an earlier one. A repeat of the latest write still waiting for the
//! same target (a double click, a second Enter) is refused.

use std::time::Duration;

use flume::{Receiver, Sender};

/// How long quitting waits for unfinished writes.
pub const QUIT_LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Writes {
    /// Closes when the newest write is over.
    tail: Option<Receiver<()>>,
    /// Unfinished writes, oldest first: `(id, target, operation)`.
    pending: Vec<(u64, String, String)>,
    next: u64,
}

/// One write's place in the line.
pub struct Turn {
    pub id: u64,
    prev: Option<Receiver<()>>,
    done: Sender<()>,
}

impl Writes {
    /// `None` when `op` is already the latest write waiting for `target`.
    ///
    /// At `let (done, wait) = flume::bounded(0);`: Nothing is ever sent: the receiver wakes when
    /// the sender is dropped.
    pub fn begin(&mut self, target: &str, op: &str) -> Option<Turn> {
        let latest = self.pending.iter().rev().find(|p| p.1 == target);
        if latest.is_some_and(|p| p.2 == op) {
            return None;
        }
        self.next += 1;
        self.pending
            .push((self.next, target.to_owned(), op.to_owned()));
        let (done, wait) = flume::bounded(0);
        Some(Turn {
            id: self.next,
            prev: self.tail.replace(wait),
            done,
        })
    }

    pub fn finish(&mut self, id: u64) {
        self.pending.retain(|p| p.0 != id);
    }

    /// Whether a write for `target` is unfinished.
    pub fn pending(&self, target: &str) -> bool {
        self.pending.iter().any(|p| p.1 == target)
    }

    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Blocks until every write asked so far is over, so that quitting does not lose one. Each
    /// [`Turn`] must already be running on a background thread. Gives up after `limit`.
    ///
    /// At `let _ = tail.recv_timeout(limit);`: Nothing is sent: this returns when the newest write
    /// drops its sender.
    pub fn drain(&self, limit: Duration) {
        if let Some(tail) = self.tail.as_ref().filter(|_| self.busy()) {
            let _ = tail.recv_timeout(limit);
        }
    }
}

impl Turn {
    /// Waits for the writes before this one, then does `work`. Run it on a background thread.
    pub async fn run<T>(self, work: impl FnOnce() -> T) -> T {
        if let Some(prev) = self.prev {
            let _ = prev.recv_async().await;
        }
        let out = work();
        drop(self.done);
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// At `let back = w.begin("kiln-1", …`: Back again: it is not the latest any more, so it must
    /// be written.
    #[test]
    fn only_a_repeat_of_the_latest_waiting_write_is_refused() {
        let mut w = Writes::default();
        let todo = w.begin("kiln-1", "state:todo").unwrap();
        assert!(w.begin("kiln-1", "state:todo").is_none());
        assert!(w.begin("kiln-2", "state:todo").is_some());
        assert!(w.begin("kiln-1", "state:doing").is_some());
        let back = w.begin("kiln-1", "state:todo").unwrap();
        assert!(w.pending("kiln-1") && w.busy());
        w.finish(todo.id);
        assert!(w.begin("kiln-1", "state:todo").is_none());
        w.finish(back.id);
        assert!(w.pending("kiln-1"));
    }

    #[test]
    fn writes_run_in_the_order_asked_even_when_started_backwards() {
        let mut w = Writes::default();
        let order = Arc::new(Mutex::new(Vec::new()));
        let turns: Vec<Turn> = (0..4)
            .map(|i| w.begin("kiln-1", &i.to_string()).unwrap())
            .collect();
        let threads: Vec<_> = turns
            .into_iter()
            .enumerate()
            .rev()
            .map(|(i, turn)| {
                let order = order.clone();
                std::thread::spawn(move || {
                    gpui::block_on(turn.run(|| order.lock().unwrap().push(i)));
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(*order.lock().unwrap(), [0, 1, 2, 3]);
    }

    #[test]
    fn draining_waits_for_the_queued_writes() {
        let mut w = Writes::default();
        w.drain(QUIT_LIMIT);
        let written = Arc::new(Mutex::new(0));
        let threads: Vec<_> = (0..2)
            .map(|i| {
                let turn = w.begin("kiln-1", &i.to_string()).unwrap();
                let written = written.clone();
                std::thread::spawn(move || {
                    gpui::block_on(turn.run(|| {
                        std::thread::sleep(Duration::from_millis(50));
                        *written.lock().unwrap() += 1;
                    }));
                })
            })
            .collect();
        w.drain(QUIT_LIMIT);
        assert_eq!(*written.lock().unwrap(), 2);
        threads.into_iter().for_each(|t| t.join().unwrap());
    }

    #[test]
    fn a_dropped_turn_does_not_block_the_next() {
        let mut w = Writes::default();
        drop(w.begin("a", "1"));
        let next = w.begin("a", "2").unwrap();
        assert_eq!(gpui::block_on(next.run(|| 7)), 7);
    }
}
