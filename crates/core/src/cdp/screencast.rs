//! One connection to the browser's DevTools socket on its own thread. It follows the newest
//! page (the agent's Playwright opens and closes them), streams its screencast into a
//! one-frame slot, and sends it the take-over input.
//!
//! Dropping the [`Screencast`] stops the screencast and closes the socket without blocking.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use super::{Command, Endpoint, FrameMeta, MAX_MESSAGE, is_content, message, parse_frame};

/// The browser sends the next frame only after an ack, so this caps the frame rate (20 fps).
const ACK_EVERY: Duration = Duration::from_millis(50);
/// How long the socket is read before queued input is looked at again.
const TICK: Duration = Duration::from_millis(10);
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// The newest screencast frame.
#[derive(Debug)]
pub struct Frame {
    /// Rises with every frame.
    pub seq: u64,
    pub jpeg: Vec<u8>,
    pub meta: FrameMeta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Connecting,
    /// Attached to a page.
    Live,
    /// The connection is over, and why.
    Ended(String),
}

#[derive(Debug)]
struct Shared {
    frame: Option<Arc<Frame>>,
    status: Status,
    url: String,
}

enum Request {
    Input(Vec<Command>),
    Paused(bool),
}

#[derive(Debug)]
pub struct Screencast {
    shared: Arc<Mutex<Shared>>,
    tx: flume::Sender<Request>,
    wake: flume::Receiver<()>,
}

impl std::fmt::Debug for Request {
    /// At `f.write_str("Request")`: Never the input itself: it can be a password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Request")
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Screencast {
    /// Starts connecting; never blocks.
    pub fn connect(endpoint: Endpoint) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            frame: None,
            status: Status::Connecting,
            url: String::new(),
        }));
        let (tx, rx) = flume::unbounded();
        let (wake_tx, wake) = flume::bounded(1);
        let theirs = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("cdp-screencast".into())
            .spawn(move || {
                let why = match Connection::open(&endpoint, &rx, &wake_tx, &theirs) {
                    Ok(mut c) => c.run().err(),
                    Err(e) => Some(e),
                };
                lock(&theirs).status = Status::Ended(why.unwrap_or_else(|| "closed".into()));
                let _ = wake_tx.try_send(());
            });
        if let Err(e) = spawned {
            lock(&shared).status = Status::Ended(e.to_string());
        }
        Self { shared, tx, wake }
    }

    /// Gets a message after a new frame or a change of status or URL; disconnects when the
    /// connection is over.
    pub fn wake(&self) -> flume::Receiver<()> {
        self.wake.clone()
    }

    pub fn latest(&self) -> Option<Arc<Frame>> {
        lock(&self.shared).frame.clone()
    }

    pub fn status(&self) -> Status {
        lock(&self.shared).status.clone()
    }

    /// The URL of the page shown.
    pub fn url(&self) -> String {
        lock(&self.shared).url.clone()
    }

    /// Queues input for the page. It is dropped, not replayed, when no page is attached.
    pub fn send(&self, input: Vec<Command>) {
        if !input.is_empty() {
            let _ = self.tx.send(Request::Input(input));
        }
    }

    /// Stops the frames while nothing shows them.
    pub fn set_paused(&self, paused: bool) {
        let _ = self.tx.send(Request::Paused(paused));
    }
}

/// The page being attached or shown.
struct Page {
    target: String,
    /// `None` until `Target.attachToTarget` answers.
    session: Option<String>,
    attach: u64,
}

/// The next message, or `None` after a [`TICK`] without one.
///
/// Not a read timeout: on Windows a timed `recv` (`SO_RCVTIMEO`) can fail with
/// `ERROR_IO_PENDING` (997) instead, which leaves the connection unusable. The socket is
/// non-blocking for the read only, so writes still block.
pub(super) fn poll_message(
    ws: &mut WebSocket<TcpStream>,
) -> Result<Option<Message>, tungstenite::Error> {
    ws.get_ref().set_nonblocking(true)?;
    let read = ws.read();
    ws.get_ref().set_nonblocking(false)?;
    match read {
        Ok(message) => Ok(Some(message)),
        Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock => {
            std::thread::sleep(TICK);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// The DevTools WebSocket of `endpoint`, to be read with [`poll_message`].
pub(super) fn open_socket(endpoint: &Endpoint) -> Result<WebSocket<TcpStream>, String> {
    open_socket_with(endpoint, MAX_MESSAGE)
}

/// [`open_socket`] that accepts messages of up to `max` bytes.
pub(super) fn open_socket_with(
    endpoint: &Endpoint,
    max: usize,
) -> Result<WebSocket<TcpStream>, String> {
    let text = |e: &dyn std::fmt::Display| format!("cannot connect: {e}");
    let addr = SocketAddr::from(([127, 0, 0, 1], endpoint.port));
    let stream = TcpStream::connect_timeout(&addr, IO_TIMEOUT).map_err(|e| text(&e))?;
    stream
        .set_read_timeout(Some(IO_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(IO_TIMEOUT)))
        .and_then(|()| stream.set_nodelay(true))
        .map_err(|e| text(&e))?;
    let url = format!("ws://{addr}{}", endpoint.path);
    let config = WebSocketConfig::default()
        .max_message_size(Some(max))
        .max_frame_size(Some(max));
    let (ws, _) = tungstenite::client::client_with_config(url.as_str(), stream, Some(config))
        .map_err(|e| text(&e))?;
    Ok(ws)
}

struct Connection<'a> {
    ws: WebSocket<TcpStream>,
    rx: &'a flume::Receiver<Request>,
    wake: &'a flume::Sender<()>,
    shared: &'a Mutex<Shared>,
    next_id: u64,
    /// Page targets and their URLs, oldest first.
    pages: Vec<(String, String)>,
    page: Option<Page>,
    paused: bool,
    seq: u64,
    /// The ack still owed: the frame's number and the page session.
    ack: Option<(i64, String)>,
    acked: Instant,
}

impl<'a> Connection<'a> {
    fn open(
        endpoint: &Endpoint,
        rx: &'a flume::Receiver<Request>,
        wake: &'a flume::Sender<()>,
        shared: &'a Mutex<Shared>,
    ) -> Result<Self, String> {
        let ws = open_socket(endpoint)?;
        Ok(Self {
            ws,
            rx,
            wake,
            shared,
            next_id: 0,
            pages: Vec::new(),
            page: None,
            paused: false,
            seq: 0,
            ack: None,
            acked: Instant::now(),
        })
    }

    fn send(&mut self, method: &str, params: &Value, session: Option<&str>) -> Result<u64, String> {
        self.next_id += 1;
        let text = message(self.next_id, method, params, session);
        self.ws
            .send(Message::text(text))
            .map_err(|e| format!("browser connection lost: {e}"))?;
        Ok(self.next_id)
    }

    fn session(&self) -> Option<String> {
        self.page.as_ref().and_then(|p| p.session.clone())
    }

    fn start_screencast(&mut self) -> Result<(), String> {
        let Some(session) = self.session() else {
            return Ok(());
        };
        let params = json!({
            "format": "jpeg", "quality": 70, "maxWidth": 1280, "maxHeight": 800,
            "everyNthFrame": 1,
        });
        self.send("Page.startScreencast", &params, Some(&session))?;
        Ok(())
    }

    /// Runs until the [`Screencast`] is dropped (`Ok`) or the connection fails.
    fn run(&mut self) -> Result<(), String> {
        self.send(
            "Target.setDiscoverTargets",
            &json!({ "discover": true }),
            None,
        )?;
        loop {
            loop {
                match self.rx.try_recv() {
                    Ok(Request::Input(input)) => {
                        let Some(session) = self.session() else {
                            continue;
                        };
                        for c in input {
                            self.send(c.method, &c.params, Some(&session))?;
                        }
                    }
                    Ok(Request::Paused(paused)) if paused != self.paused => {
                        self.paused = paused;
                        if paused {
                            self.stop_screencast()?;
                        } else {
                            self.start_screencast()?;
                        }
                    }
                    Ok(Request::Paused(_)) => {}
                    Err(flume::TryRecvError::Empty) => break,
                    Err(flume::TryRecvError::Disconnected) => {
                        let _ = self.stop_screencast();
                        let _ = self.ws.close(None);
                        let _ = self.ws.flush();
                        return Ok(());
                    }
                }
            }
            if self.acked.elapsed() >= ACK_EVERY
                && let Some((number, session)) = self.ack.take()
            {
                self.acked = Instant::now();
                let params = json!({ "sessionId": number });
                self.send("Page.screencastFrameAck", &params, Some(&session))?;
            }
            match poll_message(&mut self.ws) {
                Ok(Some(Message::Text(text))) => self.handle(text.as_str())?,
                Ok(Some(Message::Close(_))) => return Err("the browser closed".into()),
                Ok(_) => {}
                Err(tungstenite::Error::Capacity(e)) => {
                    return Err(format!("message from the browser too large: {e}"));
                }
                Err(_) => return Err("the browser closed".into()),
            }
        }
    }

    fn stop_screencast(&mut self) -> Result<(), String> {
        self.ack = None;
        if let Some(session) = self.session() {
            self.send("Page.stopScreencast", &json!({}), Some(&session))?;
        }
        Ok(())
    }

    /// At `let Ok(mut v) = …`: A message that is not JSON is skipped, like an unknown one.
    ///
    /// At `None => self.page = None`: The page went away first; its `targetDestroyed` follows.
    ///
    /// At `self.ack = Some((number, session));`: Owed even for a bad frame, or the stream would
    /// stall.
    fn handle(&mut self, text: &str) -> Result<(), String> {
        let Ok(mut v) = serde_json::from_str::<Value>(text) else {
            return Ok(());
        };
        if let Some(id) = v.get("id").and_then(Value::as_u64) {
            if self
                .page
                .as_ref()
                .is_some_and(|p| p.attach == id && p.session.is_none())
            {
                match v["result"]["sessionId"].as_str() {
                    Some(session) => self.attached(session.to_owned())?,
                    None => self.page = None,
                }
            }
            return Ok(());
        }
        let params = v.get_mut("params").map(Value::take).unwrap_or_default();
        match v["method"].as_str() {
            Some("Target.targetCreated" | "Target.targetInfoChanged") => {
                self.target_seen(&params["targetInfo"])?;
            }
            Some("Target.targetDestroyed") => {
                if let Some(target) = params["targetId"].as_str() {
                    self.pages.retain(|(id, _)| id != target);
                    if self.page.as_ref().is_some_and(|p| p.target == target) {
                        self.page = None;
                        self.ack = None;
                        self.follow()?;
                    }
                }
            }
            Some("Page.screencastFrame")
                if !self.paused && v["sessionId"].as_str() == self.session().as_deref() =>
            {
                if let (Some(number), Some(session)) =
                    (params["sessionId"].as_i64(), self.session())
                {
                    self.ack = Some((number, session));
                }
                if let Some((jpeg, meta)) = parse_frame(&params) {
                    self.seq += 1;
                    lock(self.shared).frame = Some(Arc::new(Frame {
                        seq: self.seq,
                        jpeg,
                        meta,
                    }));
                    let _ = self.wake.try_send(());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn target_seen(&mut self, info: &Value) -> Result<(), String> {
        let (Some(id), Some("page")) = (info["targetId"].as_str(), info["type"].as_str()) else {
            return Ok(());
        };
        let url = info["url"].as_str().unwrap_or_default();
        if url.starts_with("devtools://") {
            return Ok(());
        }
        let url: String = url.chars().take(300).collect();
        match self.pages.iter_mut().find(|(t, _)| t == id) {
            Some(known) => known.1 = url,
            None => self.pages.push((id.to_owned(), url)),
        }
        self.follow()?;
        self.publish_url();
        Ok(())
    }

    fn publish_url(&self) {
        let shown: HashMap<&str, &str> = self
            .pages
            .iter()
            .map(|(t, u)| (t.as_str(), u.as_str()))
            .collect();
        let url = self
            .page
            .as_ref()
            .and_then(|p| shown.get(p.target.as_str()))
            .copied()
            .unwrap_or_default();
        let mut shared = lock(self.shared);
        if shared.url != url {
            url.clone_into(&mut shared.url);
            drop(shared);
            let _ = self.wake.try_send(());
        }
    }

    /// Attaches to the newest page with content, else the newest one, if it is not shown.
    fn follow(&mut self) -> Result<(), String> {
        let newest = self.pages.iter().rev().find(|(_, url)| is_content(url));
        let Some(target) = newest.or(self.pages.last()).map(|(t, _)| t.clone()) else {
            return Ok(());
        };
        if self.page.as_ref().is_some_and(|p| p.target == target) {
            return Ok(());
        }
        if let Some(session) = self.session() {
            self.stop_screencast()?;
            let params = json!({ "sessionId": session });
            self.send("Target.detachFromTarget", &params, None)?;
        }
        let params = json!({ "targetId": target, "flatten": true });
        let attach = self.send("Target.attachToTarget", &params, None)?;
        self.page = Some(Page {
            target,
            session: None,
            attach,
        });
        Ok(())
    }

    fn attached(&mut self, session: String) -> Result<(), String> {
        self.send("Page.enable", &json!({}), Some(&session))?;
        if let Some(page) = &mut self.page {
            page.session = Some(session);
        }
        if !self.paused {
            self.start_screencast()?;
        }
        lock(self.shared).status = Status::Live;
        self.publish_url();
        let _ = self.wake.try_send(());
        Ok(())
    }
}
