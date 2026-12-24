//! Takes the pictures of [`crate::page_shots`] over a connection of its own: it attaches to
//! every page, waits until a loaded one rests and takes its visible part. It never scrolls,
//! resizes or clicks. A repaint is learned from a small screencast.

use std::collections::HashMap;
use std::net::TcpStream;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tungstenite::{Message, WebSocket};

use super::screencast::{open_socket_with, poll_message};
use super::{Endpoint, message};
use crate::dirs::Dirs;
use crate::page_shots::{self, Store, page_address};

/// A PNG of a large window is bigger than a screencast frame.
const MAX_PICTURE_MESSAGE: usize = 64 << 20;

#[derive(Debug, Clone, Copy)]
pub(super) struct Timing {
    /// How long a page must rest.
    pub quiet: Duration,
    /// Least time between two pictures of a page.
    pub gap: Duration,
    /// How often a screencast frame is acked, which lets the next one come.
    pub ack: Duration,
    /// When an unanswered picture is given up.
    pub answer: Duration,
}

const TIMING: Timing = Timing {
    quiet: Duration::from_secs(1),
    gap: Duration::from_secs(3),
    ack: Duration::from_millis(200),
    answer: Duration::from_secs(10),
};

/// Takes pictures of a Session's browser. Dropping it ends the connection.
#[derive(Debug)]
pub struct PageCapture {
    kept: flume::Receiver<()>,
}

impl PageCapture {
    /// Starts connecting; never blocks. Also removes the pictures of other Sessions older than
    /// `keep_days` ([`crate::settings::Settings::snapshot_prune_days`]).
    pub fn connect(endpoint: Endpoint, dirs: &Dirs, session: &str, keep_days: u32) -> Self {
        Self::start(endpoint, dirs, session, keep_days, TIMING)
    }

    pub(super) fn start(
        endpoint: Endpoint,
        dirs: &Dirs,
        session: &str,
        keep_days: u32,
        timing: Timing,
    ) -> Self {
        let (tx, kept) = flume::unbounded();
        let root = dirs.page_shots_root();
        let store = Store::new(dirs.page_shots_dir(session));
        let session = session.to_owned();
        let _ = std::thread::Builder::new()
            .name("cdp-capture".into())
            .spawn(move || {
                let age = Duration::from_secs(u64::from(keep_days) * 86_400);
                page_shots::prune(&root, age, SystemTime::now(), &[&session]);
                if let Ok(ws) = open_socket_with(&endpoint, MAX_PICTURE_MESSAGE) {
                    let mut capture = Capture {
                        ws,
                        store,
                        timing,
                        tx,
                        next_id: 0,
                        pages: HashMap::new(),
                    };
                    let _ = capture.run();
                }
            });
        Self { kept }
    }

    /// One message for each picture kept. Disconnects when the browser is gone.
    pub fn kept(&self) -> flume::Receiver<()> {
        self.kept.clone()
    }
}

struct Page {
    url: String,
    attach: u64,
    session: Option<String>,
    /// The message ID of the `document.readyState` question.
    ready: u64,
    loading: bool,
    /// Something changed since the last picture was asked for.
    changed: bool,
    moved: Instant,
    asked: Option<Instant>,
    pending: Option<Pending>,
    /// The data of the last screencast frame.
    frame: String,
    ack: Option<i64>,
    acked: Instant,
}

impl Page {
    fn moved(&mut self) {
        self.changed = true;
        self.moved = Instant::now();
    }
}

struct Pending {
    id: u64,
    at: Instant,
    taken: OffsetDateTime,
}

struct Capture {
    ws: WebSocket<TcpStream>,
    store: Store,
    timing: Timing,
    tx: flume::Sender<()>,
    next_id: u64,
    /// By target ID.
    pages: HashMap<String, Page>,
}

impl Capture {
    fn send(&mut self, method: &str, params: &Value, session: Option<&str>) -> Result<u64, ()> {
        self.next_id += 1;
        let text = message(self.next_id, method, params, session);
        self.ws.send(Message::text(text)).map_err(|_| ())?;
        Ok(self.next_id)
    }

    fn run(&mut self) -> Result<(), ()> {
        self.send(
            "Target.setDiscoverTargets",
            &json!({ "discover": true }),
            None,
        )?;
        while !self.tx.is_disconnected() {
            match poll_message(&mut self.ws) {
                Ok(Some(Message::Text(text))) => {
                    if let Ok(v) = serde_json::from_str::<Value>(text.as_str()) {
                        self.handle(&v)?;
                    }
                }
                Ok(Some(Message::Close(_))) | Err(_) => return Err(()),
                Ok(_) => {}
            }
            self.tick()?;
        }
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
        Ok(())
    }

    /// Sends the acks and asks for the pictures that are due.
    fn tick(&mut self) -> Result<(), ()> {
        let timing = self.timing;
        let mut acks = Vec::new();
        let mut due = Vec::new();
        for (target, page) in &mut self.pages {
            let Some(session) = &page.session else {
                continue;
            };
            if page.acked.elapsed() >= timing.ack
                && let Some(number) = page.ack.take()
            {
                page.acked = Instant::now();
                acks.push((number, session.clone()));
            }
            if page
                .pending
                .as_ref()
                .is_some_and(|p| p.at.elapsed() >= timing.answer)
            {
                page.pending = None;
            }
            if page.changed
                && !page.loading
                && page.pending.is_none()
                && page.moved.elapsed() >= timing.quiet
                && page.asked.is_none_or(|a| a.elapsed() >= timing.gap)
                && page_address(&page.url).is_some()
            {
                due.push((target.clone(), session.clone()));
            }
        }
        for (number, session) in acks {
            let params = json!({ "sessionId": number });
            self.send("Page.screencastFrameAck", &params, Some(&session))?;
        }
        for (target, session) in due {
            let params = json!({ "format": "png" });
            let id = self.send("Page.captureScreenshot", &params, Some(&session))?;
            if let Some(page) = self.pages.get_mut(&target) {
                page.changed = false;
                page.asked = Some(Instant::now());
                page.pending = Some(Pending {
                    id,
                    at: Instant::now(),
                    taken: OffsetDateTime::now_utc(),
                });
            }
        }
        Ok(())
    }

    fn handle(&mut self, v: &Value) -> Result<(), ()> {
        if let Some(id) = v["id"].as_u64() {
            return self.answered(id, &v["result"]);
        }
        let params = &v["params"];
        let method = v["method"].as_str().unwrap_or_default();
        match method {
            "Target.targetCreated" | "Target.targetInfoChanged" => {
                return self.target_seen(&params["targetInfo"]);
            }
            "Target.targetDestroyed" => {
                if let Some(target) = params["targetId"].as_str() {
                    self.pages.remove(target);
                }
                return Ok(());
            }
            _ => {}
        }
        let Some(session) = v["sessionId"].as_str() else {
            return Ok(());
        };
        let Some((target, page)) = self
            .pages
            .iter_mut()
            .find(|(_, p)| p.session.as_deref() == Some(session))
        else {
            return Ok(());
        };
        let main_frame = params["frameId"].as_str() == Some(target);
        match method {
            "Page.frameStartedLoading" if main_frame => {
                page.loading = true;
                page.moved();
            }
            "Page.frameStoppedLoading" if main_frame => {
                page.loading = false;
                page.moved();
            }
            "Page.loadEventFired" => {
                page.loading = false;
                page.moved();
            }
            "Page.navigatedWithinDocument" => page.moved(),
            "Page.screencastFrame" => {
                page.ack = params["sessionId"].as_i64();
                let data = params["data"].as_str().unwrap_or_default();
                if page.frame != data {
                    data.clone_into(&mut page.frame);
                    page.moved();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn target_seen(&mut self, info: &Value) -> Result<(), ()> {
        let (Some(target), Some("page")) = (info["targetId"].as_str(), info["type"].as_str())
        else {
            return Ok(());
        };
        let url = info["url"].as_str().unwrap_or_default();
        if let Some(page) = self.pages.get_mut(target) {
            if page.url != url {
                url.clone_into(&mut page.url);
                page.moved();
            }
            return Ok(());
        }
        if url.starts_with("devtools://") {
            return Ok(());
        }
        let params = json!({ "targetId": target, "flatten": true });
        let attach = self.send("Target.attachToTarget", &params, None)?;
        let now = Instant::now();
        let page = Page {
            url: url.to_owned(),
            attach,
            session: None,
            ready: 0,
            loading: false,
            changed: true,
            moved: now,
            asked: None,
            pending: None,
            frame: String::new(),
            ack: None,
            acked: now,
        };
        self.pages.insert(target.to_owned(), page);
        Ok(())
    }

    fn answered(&mut self, id: u64, result: &Value) -> Result<(), ()> {
        let attached = self
            .pages
            .iter()
            .find(|(_, p)| p.attach == id && p.session.is_none())
            .map(|(t, _)| t.clone());
        if let Some(target) = attached {
            let Some(session) = result["sessionId"].as_str() else {
                self.pages.remove(&target);
                return Ok(());
            };
            self.send("Page.enable", &json!({}), Some(session))?;
            let params = json!({ "expression": "document.readyState", "returnByValue": true });
            let ready = self.send("Runtime.evaluate", &params, Some(session))?;
            let params = json!({
                "format": "jpeg", "quality": 20, "maxWidth": 320, "maxHeight": 320,
            });
            self.send("Page.startScreencast", &params, Some(session))?;
            if let Some(page) = self.pages.get_mut(&target) {
                page.session = Some(session.to_owned());
                page.ready = ready;
                page.moved();
            }
            return Ok(());
        }
        for page in self.pages.values_mut() {
            if page.ready == id {
                let state = result["result"]["value"].as_str();
                if state.is_some_and(|s| s != "complete") {
                    page.loading = true;
                }
                break;
            }
            if page.pending.as_ref().is_some_and(|p| p.id == id) {
                let Some(pending) = page.pending.take() else {
                    break;
                };
                if page.loading || page.moved > pending.at {
                    page.changed = true;
                    break;
                }
                let png = result["data"]
                    .as_str()
                    .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok());
                if png.is_some_and(|png| self.store.add(&page.url, &png, pending.taken)) {
                    let _ = self.tx.send(());
                }
                break;
            }
        }
        Ok(())
    }
}
