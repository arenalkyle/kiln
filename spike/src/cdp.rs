//! Chrome DevTools Protocol helpers (pure: no sockets, no GPUI).

use serde::Deserialize;
use serde_json::{json, Value};

/// Parses the contents of Chromium's `DevToolsActivePort` file: the port on
/// line one, the browser websocket path on line two.
pub fn parse_devtools_active_port(text: &str) -> Option<(u16, String)> {
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    if port == 0 {
        return None;
    }
    let path = lines.next()?.trim();
    if path.is_empty() {
        return None;
    }
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    Some((port, path))
}

/// Builds a CDP command message. `session_id` targets a flattened session.
pub fn command(id: u64, method: &str, params: Value, session_id: Option<&str>) -> String {
    let mut v = json!({ "id": id, "method": method, "params": params });
    if let Some(s) = session_id {
        v["sessionId"] = json!(s);
    }
    v.to_string()
}

/// An incoming CDP message.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Response {
        id: u64,
        result: Result<Value, String>,
    },
    Event {
        method: String,
        params: Value,
        session_id: Option<String>,
    },
}

pub fn parse_message(text: &str) -> Option<Incoming> {
    let v: Value = serde_json::from_str(text).ok()?;
    if let Some(id) = v.get("id").and_then(Value::as_u64) {
        let result = match v.get("error") {
            Some(e) => Err(e
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("error")
                .to_string()),
            None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
        };
        return Some(Incoming::Response { id, result });
    }
    let method = v.get("method")?.as_str()?.to_string();
    Some(Incoming::Event {
        method,
        params: v.get("params").cloned().unwrap_or(Value::Null),
        session_id: v.get("sessionId").and_then(Value::as_str).map(String::from),
    })
}

/// Metadata delivered with each `Page.screencastFrame`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameMeta {
    pub device_width: f64,
    pub device_height: f64,
    #[serde(default)]
    pub offset_top: f64,
}

/// A parsed screencast frame (still base64 jpeg).
#[derive(Debug, Clone, PartialEq)]
pub struct ScreencastFrame {
    pub data: String,
    pub ack_session: i64,
    pub meta: FrameMeta,
}

pub fn parse_screencast_frame(params: &Value) -> Option<ScreencastFrame> {
    Some(ScreencastFrame {
        data: params.get("data")?.as_str()?.to_string(),
        ack_session: params.get("sessionId")?.as_i64()?,
        meta: serde_json::from_value(params.get("metadata")?.clone()).ok()?,
    })
}

/// Maps a point inside a panel (`panel_w` x `panel_h` pixels, point relative to
/// the panel's top left) to page CSS coordinates using the frame metadata.
/// Returns `None` for degenerate sizes; clamps points outside the panel.
pub fn scale_point(
    x: f64,
    y: f64,
    panel_w: f64,
    panel_h: f64,
    meta: &FrameMeta,
) -> Option<(f64, f64)> {
    if panel_w <= 0.0 || panel_h <= 0.0 || meta.device_width <= 0.0 || meta.device_height <= 0.0 {
        return None;
    }
    let fx = (x / panel_w).clamp(0.0, 1.0);
    let fy = (y / panel_h).clamp(0.0, 1.0);
    Some((fx * meta.device_width, fy * meta.device_height))
}

/// The rectangle (x, y, w, h) inside a panel where a frame of aspect ratio
/// `frame_w`:`frame_h` is drawn with "contain" scaling, centered.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseKind {
    Moved,
    Pressed,
    Released,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    None,
    Left,
    Middle,
    Right,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Button::None => "none",
            Button::Left => "left",
            Button::Middle => "middle",
            Button::Right => "right",
        }
    }
}

/// Modifier bitmask for CDP: Alt=1, Ctrl=2, Meta=4, Shift=8.
pub fn modifier_bits(alt: bool, ctrl: bool, meta: bool, shift: bool) -> u8 {
    u8::from(alt) | u8::from(ctrl) << 1 | u8::from(meta) << 2 | u8::from(shift) << 3
}

/// Params for `Input.dispatchMouseEvent` (move / press / release).
pub fn mouse_params(kind: MouseKind, x: f64, y: f64, button: Button, modifiers: u8) -> Value {
    let ty = match kind {
        MouseKind::Moved => "mouseMoved",
        MouseKind::Pressed => "mousePressed",
        MouseKind::Released => "mouseReleased",
    };
    let mut v =
        json!({ "type": ty, "x": x, "y": y, "modifiers": modifiers, "button": button.name() });
    if kind != MouseKind::Moved {
        v["clickCount"] = json!(1);
    }
    v
}

/// Params for `Input.dispatchMouseEvent` of type `mouseWheel`.
pub fn wheel_params(x: f64, y: f64, delta_x: f64, delta_y: f64, modifiers: u8) -> Value {
    json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": delta_x, "deltaY": delta_y, "modifiers": modifiers })
}

/// CDP key description for a GPUI key name.
struct KeyInfo {
    key: &'static str,
    code: &'static str,
    vk: u32,
}

fn named_key(name: &str) -> Option<KeyInfo> {
    let (key, code, vk) = match name {
        "enter" => ("Enter", "Enter", 13),
        "backspace" => ("Backspace", "Backspace", 8),
        "tab" => ("Tab", "Tab", 9),
        "escape" => ("Escape", "Escape", 27),
        "delete" => ("Delete", "Delete", 46),
        "left" => ("ArrowLeft", "ArrowLeft", 37),
        "up" => ("ArrowUp", "ArrowUp", 38),
        "right" => ("ArrowRight", "ArrowRight", 39),
        "down" => ("ArrowDown", "ArrowDown", 40),
        "home" => ("Home", "Home", 36),
        "end" => ("End", "End", 35),
        "pageup" => ("PageUp", "PageUp", 33),
        "pagedown" => ("PageDown", "PageDown", 34),
        _ => return None,
    };
    Some(KeyInfo { key, code, vk })
}

/// Builds the `Input.dispatchKeyEvent` params for one key press: a down event
/// and an up event. Printable keys (with `key_char` and no ctrl/alt/meta) send
/// `keyDown` with `text` so the page receives character input; others send
/// `rawKeyDown`. Returns an empty list for keys we cannot map.
pub fn key_events(key: &str, key_char: Option<&str>, modifiers: u8) -> Vec<Value> {
    let command_mods = modifiers & 0b0111 != 0; // alt, ctrl or meta
    if let Some(k) = named_key(key) {
        let mut down = json!({
            "type": "rawKeyDown", "key": k.key, "code": k.code,
            "windowsVirtualKeyCode": k.vk, "nativeVirtualKeyCode": k.vk, "modifiers": modifiers,
        });
        // Enter must also produce a char event so forms submit.
        if key == "enter" && !command_mods {
            down["type"] = json!("keyDown");
            down["text"] = json!("\r");
        }
        let up = json!({
            "type": "keyUp", "key": k.key, "code": k.code,
            "windowsVirtualKeyCode": k.vk, "nativeVirtualKeyCode": k.vk, "modifiers": modifiers,
        });
        return vec![down, up];
    }
    let text = match key_char {
        Some(c) if !c.is_empty() => c,
        _ if key == "space" => " ",
        _ => return Vec::new(),
    };
    let ch = text.chars().next().unwrap_or(' ');
    let vk = if ch.is_ascii_alphabetic() {
        ch.to_ascii_uppercase() as u32
    } else if ch.is_ascii_digit() || ch == ' ' {
        ch as u32
    } else {
        0
    };
    let mut down = json!({
        "type": if command_mods { "rawKeyDown" } else { "keyDown" },
        "key": text, "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk, "modifiers": modifiers,
    });
    if !command_mods {
        down["text"] = json!(text);
        down["unmodifiedText"] = json!(text);
    }
    let up = json!({
        "type": "keyUp", "key": text, "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk, "modifiers": modifiers,
    });
    vec![down, up]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_port_parsing() {
        assert_eq!(
            parse_devtools_active_port("9222\n/devtools/browser/abc-123\n"),
            Some((9222, "/devtools/browser/abc-123".into()))
        );
        assert_eq!(
            parse_devtools_active_port("51234\r\ndevtools/browser/x\r\n"),
            Some((51234, "/devtools/browser/x".into()))
        );
        assert_eq!(parse_devtools_active_port(""), None);
        assert_eq!(parse_devtools_active_port("abc\n/x"), None);
        assert_eq!(parse_devtools_active_port("0\n/x"), None);
        assert_eq!(parse_devtools_active_port("9222\n"), None);
    }

    #[test]
    fn command_building() {
        let c: Value =
            serde_json::from_str(&command(7, "Page.navigate", json!({"url": "x"}), None)).unwrap();
        assert_eq!(c["id"], 7);
        assert_eq!(c["method"], "Page.navigate");
        assert_eq!(c["params"]["url"], "x");
        assert!(c.get("sessionId").is_none());
        let c: Value = serde_json::from_str(&command(8, "A.b", json!({}), Some("S1"))).unwrap();
        assert_eq!(c["sessionId"], "S1");
    }

    #[test]
    fn message_parsing() {
        assert_eq!(
            parse_message(r#"{"id":3,"result":{"a":1}}"#),
            Some(Incoming::Response {
                id: 3,
                result: Ok(json!({"a": 1}))
            })
        );
        assert_eq!(
            parse_message(r#"{"id":4,"error":{"code":-1,"message":"nope"}}"#),
            Some(Incoming::Response {
                id: 4,
                result: Err("nope".into())
            })
        );
        assert_eq!(
            parse_message(r#"{"method":"Page.screencastFrame","params":{"x":1},"sessionId":"S"}"#),
            Some(Incoming::Event {
                method: "Page.screencastFrame".into(),
                params: json!({"x": 1}),
                session_id: Some("S".into())
            })
        );
        assert_eq!(parse_message("not json"), None);
        assert_eq!(parse_message(r#"{"foo":1}"#), None);
    }

    #[test]
    fn frame_parsing() {
        let p = json!({
            "data": "AAAA", "sessionId": 5,
            "metadata": {"offsetTop": 0, "pageScaleFactor": 1, "deviceWidth": 800.0, "deviceHeight": 600.0, "scrollOffsetX": 0, "scrollOffsetY": 0}
        });
        let f = parse_screencast_frame(&p).unwrap();
        assert_eq!(f.ack_session, 5);
        assert_eq!(f.meta.device_width, 800.0);
        assert!(parse_screencast_frame(&json!({"data": "x"})).is_none());
    }

    #[test]
    fn scaling() {
        let m = FrameMeta {
            device_width: 800.0,
            device_height: 600.0,
            offset_top: 0.0,
        };
        assert_eq!(
            scale_point(200.0, 150.0, 400.0, 300.0, &m),
            Some((400.0, 300.0))
        );
        assert_eq!(
            scale_point(-5.0, 999.0, 400.0, 300.0, &m),
            Some((0.0, 600.0))
        );
        assert_eq!(scale_point(1.0, 1.0, 0.0, 300.0, &m), None);
        let bad = FrameMeta {
            device_width: 0.0,
            ..m
        };
        assert_eq!(scale_point(1.0, 1.0, 10.0, 10.0, &bad), None);
    }

    #[test]
    fn contain_letterboxes() {
        // 4:3 frame in a wide panel: pillarboxed.
        let (x, y, w, h) = contain_rect(1000.0, 300.0, 400.0, 300.0);
        assert_eq!((x, y, w, h), (300.0, 0.0, 400.0, 300.0));
        let (x, y, w, h) = contain_rect(400.0, 600.0, 400.0, 300.0);
        assert_eq!((x, y, w, h), (0.0, 150.0, 400.0, 300.0));
        assert_eq!(contain_rect(0.0, 1.0, 1.0, 1.0), (0.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn mouse_and_wheel() {
        let p = mouse_params(MouseKind::Pressed, 1.0, 2.0, Button::Left, 0);
        assert_eq!(p["type"], "mousePressed");
        assert_eq!(p["button"], "left");
        assert_eq!(p["clickCount"], 1);
        let p = mouse_params(MouseKind::Moved, 1.0, 2.0, Button::None, 8);
        assert_eq!(p["type"], "mouseMoved");
        assert!(p.get("clickCount").is_none());
        assert_eq!(p["modifiers"], 8);
        let p = wheel_params(1.0, 2.0, 0.0, 120.0, 0);
        assert_eq!(p["type"], "mouseWheel");
        assert_eq!(p["deltaY"], 120.0);
        assert_eq!(modifier_bits(true, false, false, true), 9);
    }

    #[test]
    fn keys() {
        let ev = key_events("a", Some("a"), 0);
        assert_eq!(ev.len(), 2);
        assert_eq!(ev[0]["type"], "keyDown");
        assert_eq!(ev[0]["text"], "a");
        assert_eq!(ev[0]["windowsVirtualKeyCode"], 65);
        assert_eq!(ev[1]["type"], "keyUp");
        let ev = key_events("a", Some("a"), 2); // ctrl+a: no text
        assert_eq!(ev[0]["type"], "rawKeyDown");
        assert!(ev[0].get("text").is_none());
        let ev = key_events("enter", None, 0);
        assert_eq!(ev[0]["text"], "\r");
        let ev = key_events("left", None, 0);
        assert_eq!(ev[0]["key"], "ArrowLeft");
        assert_eq!(ev[0]["type"], "rawKeyDown");
        assert_eq!(key_events("space", None, 0)[0]["text"], " ");
        assert!(key_events("f13", None, 0).is_empty());
    }
}
