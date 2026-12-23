//! Chrome DevTools Protocol for the Session browser's screencast panel (12.2): messages, frame
//! parsing and point mapping here, take-over input in [`input`], the connection in
//! [`screencast`]. No UI: frames leave as JPEG bytes for the caller to decode.

pub mod capture;
pub mod fake;
pub mod input;
pub mod pages;
pub mod screencast;
#[cfg(test)]
mod tests;

use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

pub use capture::PageCapture;
pub use input::{Button, InputState, Modifiers};
pub use pages::{PageWatch, is_content};
pub use screencast::{Frame, Screencast, Status};

/// Largest CDP message (and WebSocket frame) accepted from the browser. A 1280x800 JPEG is a
/// few hundred KiB; anything near this is not a screencast.
pub const MAX_MESSAGE: usize = 8 << 20;

/// The DevTools WebSocket of a browser on this machine. There is no host on purpose: the
/// connection only ever goes to `127.0.0.1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub port: u16,
    pub path: String,
}

/// A command for the page, without its message ID.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub method: &'static str,
    pub params: Value,
}

fn message(id: u64, method: &str, params: &Value, session: Option<&str>) -> String {
    let mut v = json!({ "id": id, "method": method, "params": params });
    if let Some(s) = session {
        v["sessionId"] = json!(s);
    }
    v.to_string()
}

/// Metadata of a `Page.screencastFrame`, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameMeta {
    pub device_width: f64,
    pub device_height: f64,
}

impl FrameMeta {
    fn is_sane(self) -> bool {
        [self.device_width, self.device_height]
            .iter()
            .all(|v| v.is_finite() && *v >= 1.0 && *v <= 16_384.0)
    }
}

/// The JPEG and metadata of a `Page.screencastFrame` event; `None` if it is malformed.
fn parse_frame(params: &Value) -> Option<(Vec<u8>, FrameMeta)> {
    let meta: FrameMeta = serde_json::from_value(params.get("metadata")?.clone()).ok()?;
    let data = params.get("data")?.as_str()?;
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    (meta.is_sane() && jpeg.starts_with(&[0xff, 0xd8])).then_some((jpeg, meta))
}

/// Where a `frame_w`:`frame_h` picture sits in a panel, scaled to fit and centred:
/// `(x, y, width, height)`.
pub fn contain_rect(
    panel_w: f64,
    panel_h: f64,
    frame_w: f64,
    frame_h: f64,
) -> (f64, f64, f64, f64) {
    if panel_w <= 0.0 || panel_h <= 0.0 || frame_w <= 0.0 || frame_h <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let s = (panel_w / frame_w).min(panel_h / frame_h);
    let (w, h) = (frame_w * s, frame_h * s);
    ((panel_w - w) / 2.0, (panel_h - h) / 2.0, w, h)
}

/// Maps a point relative to the panel's top left to page CSS coordinates, clamped to the page.
pub fn to_page(x: f64, y: f64, panel_w: f64, panel_h: f64, meta: &FrameMeta) -> Option<(f64, f64)> {
    let (rx, ry, rw, rh) = contain_rect(panel_w, panel_h, meta.device_width, meta.device_height);
    if rw <= 0.0 || rh <= 0.0 {
        return None;
    }
    Some((
        ((x - rx) / rw).clamp(0.0, 1.0) * meta.device_width,
        ((y - ry) / rh).clamp(0.0, 1.0) * meta.device_height,
    ))
}
