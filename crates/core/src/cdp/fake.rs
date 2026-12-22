//! A stand-in browser for tests and `--smoke`: a DevTools WebSocket on loopback that records
//! the commands it gets and sends what the test tells it to. It answers
//! `Target.attachToTarget` by itself, with the session `s-<targetId>`.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpListener};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Value, json};
use tungstenite::Message;

use super::Endpoint;

/// A 4x4 grey JPEG.
pub const JPEG: &str = "/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDAAgGBgcGBQgHBwcJCQgKDBQNDAsLDBkSEw8UHRofHh0aHBwgJC4nICIsIxwcKDcpLDAxNDQ0Hyc5PTgyPC4zNDL/2wBDAQkJCQwLDBgNDRgyIRwhMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjIyMjL/wAARCAAEAAQDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwAooooA/9k=";

const WAIT: Duration = Duration::from_secs(10);

pub struct FakeBrowser {
    pub endpoint: Endpoint,
    received: flume::Receiver<Value>,
    outgoing: flume::Sender<String>,
}

impl FakeBrowser {
    /// Listens for one client. The thread ends when the client or this value goes.
    pub fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let endpoint = Endpoint {
            port: listener.local_addr()?.port(),
            path: "/devtools/browser/fake".into(),
        };
        let (got_tx, received) = flume::unbounded();
        let (outgoing, out_rx) = flume::unbounded::<String>();
        std::thread::Builder::new()
            .name("fake-cdp".into())
            .spawn(move || {
                let Ok((stream, _)) = listener.accept() else {
                    return;
                };
                let Ok(mut ws) = tungstenite::accept(stream) else {
                    return;
                };
                let _ = ws
                    .get_ref()
                    .set_read_timeout(Some(Duration::from_millis(5)));
                loop {
                    loop {
                        match out_rx.try_recv() {
                            Ok(text) => {
                                if ws.send(Message::text(text)).is_err() {
                                    return;
                                }
                            }
                            Err(flume::TryRecvError::Empty) => break,
                            Err(flume::TryRecvError::Disconnected) => return,
                        }
                    }
                    match ws.read() {
                        Ok(Message::Text(text)) => {
                            let Ok(v) = serde_json::from_str::<Value>(text.as_str()) else {
                                continue;
                            };
                            if v["method"] == "Target.attachToTarget" {
                                let session = format!(
                                    "s-{}",
                                    v["params"]["targetId"].as_str().unwrap_or_default()
                                );
                                let answer =
                                    json!({ "id": v["id"], "result": { "sessionId": session } });
                                if ws.send(Message::text(answer.to_string())).is_err() {
                                    return;
                                }
                            }
                            if got_tx.send(v).is_err() {
                                return;
                            }
                        }
                        Ok(_) => {}
                        Err(tungstenite::Error::Io(e))
                            if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                        Err(_) => return,
                    }
                }
            })?;
        Ok(Self {
            endpoint,
            received,
            outgoing,
        })
    }

    pub fn send_raw(&self, text: String) {
        let _ = self.outgoing.send(text);
    }

    pub fn open_page(&self, target: &str, url: &str) {
        let info = json!({ "targetId": target, "type": "page", "url": url });
        let event = json!({ "method": "Target.targetCreated", "params": { "targetInfo": info } });
        self.send_raw(event.to_string());
    }

    pub fn close_page(&self, target: &str) {
        let event = json!({ "method": "Target.targetDestroyed", "params": { "targetId": target } });
        self.send_raw(event.to_string());
    }

    /// Sends a frame of `target`'s session; `data` is base64.
    pub fn frame(&self, target: &str, number: i64, data: &str) {
        let event = json!({
            "method": "Page.screencastFrame",
            "sessionId": format!("s-{target}"),
            "params": {
                "data": data, "sessionId": number,
                "metadata": { "deviceWidth": 400, "deviceHeight": 400 },
            },
        });
        self.send_raw(event.to_string());
    }

    /// The bytes of [`JPEG`].
    pub fn jpeg() -> Vec<u8> {
        base64::engine::general_purpose::STANDARD
            .decode(JPEG)
            .unwrap_or_default()
    }

    /// The commands received up to and including the next `method`; `None` if it does not
    /// come in 10 s.
    pub fn until(&self, method: &str) -> Option<Vec<Value>> {
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        loop {
            let v = self.received.recv_deadline(deadline).ok()?;
            let done = v["method"] == method;
            seen.push(v);
            if done {
                return Some(seen);
            }
        }
    }

    /// The commands received since the last look, without waiting.
    pub fn drain(&self) -> Vec<Value> {
        self.received.try_iter().collect()
    }
}
