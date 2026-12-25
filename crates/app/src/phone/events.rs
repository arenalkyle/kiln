//! Changes as server-sent events (ADR-0023). A stream checks its token, and Funnel, before
//! each event, and ends when either fails.

use std::collections::HashMap;
use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::phone::{Hub, api, lock};

/// Streams at once, so that half of the server's connections stay free for requests.
const MOST: usize = 4;
const PER_PHONE: usize = 2;
/// How often a stream looks for changes.
const LOOK_EVERY: Duration = Duration::from_millis(1000);
/// After this long without an event, an empty line finds out whether the phone is still there.
const BEAT: Duration = Duration::from_secs(15);

/// Said when nothing else was for [`BEAT`], so that the page knows the stream is alive. A
/// comment would not reach its script.
pub(super) const BEAT_EVENT: &str = "event: beat\ndata: 1\n\n";

/// The phone of each stream that is open.
pub type Streams = Arc<Mutex<Vec<String>>>;

/// One open stream's place; given back when dropped.
pub struct Place {
    open: Streams,
    phone: String,
}

impl Place {
    /// `None` when [`MOST`] streams are open, or [`PER_PHONE`] of `phone`.
    pub fn take(open: &Streams, phone: &str) -> Option<Self> {
        let mut held = lock(open);
        if held.len() >= MOST || held.iter().filter(|p| *p == phone).count() >= PER_PHONE {
            return None;
        }
        held.push(phone.to_owned());
        drop(held);
        Some(Self {
            open: open.clone(),
            phone: phone.to_owned(),
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut held = lock(&self.open);
        if let Some(at) = held.iter().position(|p| *p == self.phone) {
            held.remove(at);
        }
    }
}

/// Whether the phone with `token` may still be told things.
fn allowed(hub: &Hub, token: &str, stop: &AtomicBool) -> bool {
    !stop.load(Ordering::SeqCst)
        && hub.address().is_some()
        && hub.pairing().authorise(token, SystemTime::now()).is_some()
}

/// Sends every section once, then each one again as it changes, until the phone is gone, is
/// unpaired, or the server or the way to it ends.
pub fn run(
    mut to: TcpStream,
    hub: &Hub,
    token: &str,
    stop: &AtomicBool,
    write_time: Duration,
) -> io::Result<()> {
    to.set_write_timeout(Some(write_time))?;
    if !allowed(hub, token, stop) {
        return Ok(());
    }
    to.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\
          X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
    )?;
    let mut sent: HashMap<&str, String> = HashMap::new();
    let mut last = Instant::now();
    while allowed(hub, token, stop) {
        let view = api::view(hub);
        // No beat while the app does not answer: the page is then not up to date.
        let answers = view.is_ok();
        if let Ok(view) = view {
            for (name, value) in api::sections(&view) {
                // JSON has no line breaks here, so it is one `data` line.
                let data = value.to_string();
                if sent.get(name) == Some(&data) {
                    continue;
                }
                if !allowed(hub, token, stop) {
                    return Ok(());
                }
                write!(to, "event: {name}\ndata: {data}\n\n")?;
                sent.insert(name, data);
                last = Instant::now();
            }
        }
        if answers && last.elapsed() >= BEAT {
            if !allowed(hub, token, stop) {
                break;
            }
            to.write_all(BEAT_EVENT.as_bytes())?;
            last = Instant::now();
        }
        to.flush()?;
        std::thread::sleep(LOOK_EVERY);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_phone_takes_at_most_two_streams() {
        let open = Streams::default();
        let first = Place::take(&open, "a");
        let second = Place::take(&open, "a");
        assert!(first.is_some() && second.is_some());
        assert!(Place::take(&open, "a").is_none());
        let others = [Place::take(&open, "b"), Place::take(&open, "b")];
        assert!(others.iter().all(Option::is_some));
        assert!(Place::take(&open, "c").is_none());
        drop(first);
        assert!(Place::take(&open, "c").is_some());
    }
}
