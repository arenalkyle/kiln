//! Whether a browser has anything to show: watches its page targets without attaching to one.

use std::collections::HashSet;
use std::io::ErrorKind;

use serde_json::{Value, json};
use tungstenite::Message;

use super::screencast::open_socket;
use super::{Endpoint, message};

/// Whether `url` is a real page: not empty, `about:blank`, a new-tab page or the dev tools.
pub fn is_content(url: &str) -> bool {
    const NOTHING: [&str; 6] = [
        "about:",
        "chrome://newtab",
        "chrome://new-tab-page",
        "chrome-search://",
        "edge://newtab",
        "devtools://",
    ];
    // `about:srcdoc` and friends are not pages of their own either.
    !url.is_empty() && !NOTHING.iter().any(|p| url.starts_with(p))
}

/// Tells when a browser starts or stops having a page with content. Dropping it ends the
/// connection.
#[derive(Debug)]
pub struct PageWatch {
    changes: flume::Receiver<bool>,
}

impl PageWatch {
    /// Starts connecting; never blocks.
    pub fn connect(endpoint: Endpoint) -> Self {
        let (tx, changes) = flume::unbounded();
        // Without the thread the sender is dropped, which reads as a lost connection.
        let _ = std::thread::Builder::new()
            .name("cdp-pages".into())
            .spawn(move || watch(&endpoint, &tx));
        Self { changes }
    }

    /// Each change of "has a page with content" (at first it has none). Disconnects when the
    /// connection is lost.
    pub fn changes(&self) -> flume::Receiver<bool> {
        self.changes.clone()
    }
}

fn watch(endpoint: &Endpoint, tx: &flume::Sender<bool>) {
    let Ok(mut ws) = open_socket(endpoint) else {
        return;
    };
    let discover = message(
        1,
        "Target.setDiscoverTargets",
        &json!({ "discover": true }),
        None,
    );
    if ws.send(Message::text(discover)).is_err() {
        return;
    }
    let mut content = HashSet::new();
    let mut had = false;
    while !tx.is_disconnected() {
        let text = match ws.read() {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(_)) => return,
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue;
            }
            Err(_) => return,
        };
        let Ok(v) = serde_json::from_str::<Value>(text.as_str()) else {
            continue;
        };
        apply(&mut content, &v);
        if had == content.is_empty() {
            had = !had;
            if tx.send(had).is_err() {
                return;
            }
        }
    }
    let _ = ws.close(None);
    let _ = ws.flush();
}

/// Keeps `content` to the IDs of the page targets that have content.
fn apply(content: &mut HashSet<String>, event: &Value) {
    let params = &event["params"];
    match event["method"].as_str() {
        Some("Target.targetCreated" | "Target.targetInfoChanged") => {
            let info = &params["targetInfo"];
            let (Some(id), Some("page")) = (info["targetId"].as_str(), info["type"].as_str())
            else {
                return;
            };
            if is_content(info["url"].as_str().unwrap_or_default()) {
                content.insert(id.to_owned());
            } else {
                content.remove(id);
            }
        }
        Some("Target.targetDestroyed") => {
            if let Some(id) = params["targetId"].as_str() {
                content.remove(id);
            }
        }
        _ => {}
    }
}
