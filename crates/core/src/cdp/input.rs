//! Take-over input: turns key and mouse events into CDP `Input` commands, remembering what is
//! held down so that it can all be released when take-over ends.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::Command;

/// Largest pasted text forwarded to the page, in bytes.
pub const MAX_PASTE: usize = 1 << 20;

const KEY: &str = "Input.dispatchKeyEvent";
const MOUSE: &str = "Input.dispatchMouseEvent";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    /// Command on macOS, the Windows key elsewhere.
    pub meta: bool,
    pub shift: bool,
}

impl Modifiers {
    /// CDP's bit mask: Alt 1, Ctrl 2, Meta 4, Shift 8.
    pub fn bits(self) -> u8 {
        u8::from(self.alt)
            | u8::from(self.ctrl) << 1
            | u8::from(self.meta) << 2
            | u8::from(self.shift) << 3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Middle => "middle",
        }
    }

    /// Its bit in CDP's `buttons` mask.
    fn bit(self) -> u8 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
            Self::Middle => 4,
        }
    }
}

/// What the page believes is held down.
#[derive(Debug, Default)]
pub struct InputState {
    /// The `keyUp` of every pressed key, by the UI's key name: the release matches the press
    /// even if the modifiers changed in between.
    keys: BTreeMap<String, Value>,
    modifiers: Modifiers,
    buttons: u8,
    at: (f64, f64),
}

/// `(key, code, virtual key)` of a named key (GPUI key names).
fn named_key(name: &str) -> Option<(&'static str, &'static str, u32)> {
    Some(match name {
        "enter" => ("Enter", "Enter", 13),
        "backspace" => ("Backspace", "Backspace", 8),
        "tab" => ("Tab", "Tab", 9),
        "escape" => ("Escape", "Escape", 27),
        "delete" => ("Delete", "Delete", 46),
        "insert" => ("Insert", "Insert", 45),
        "left" => ("ArrowLeft", "ArrowLeft", 37),
        "up" => ("ArrowUp", "ArrowUp", 38),
        "right" => ("ArrowRight", "ArrowRight", 39),
        "down" => ("ArrowDown", "ArrowDown", 40),
        "home" => ("Home", "Home", 36),
        "end" => ("End", "End", 35),
        "pageup" => ("PageUp", "PageUp", 33),
        "pagedown" => ("PageDown", "PageDown", 34),
        "f1" => ("F1", "F1", 112),
        "f2" => ("F2", "F2", 113),
        "f3" => ("F3", "F3", 114),
        "f4" => ("F4", "F4", 115),
        "f5" => ("F5", "F5", 116),
        "f6" => ("F6", "F6", 117),
        "f7" => ("F7", "F7", 118),
        "f8" => ("F8", "F8", 119),
        "f9" => ("F9", "F9", 120),
        "f10" => ("F10", "F10", 121),
        "f11" => ("F11", "F11", 122),
        "f12" => ("F12", "F12", 123),
        _ => return None,
    })
}

fn key_params(kind: &str, key: &str, code: &str, vk: u32, modifiers: u8) -> Value {
    json!({
        "type": kind, "key": key, "code": code, "modifiers": modifiers,
        "windowsVirtualKeyCode": vk, "nativeVirtualKeyCode": vk,
    })
}

fn command(method: &'static str, params: Value) -> Command {
    Command { method, params }
}

impl InputState {
    /// True while the page sees any key, modifier or button held.
    pub fn is_holding(&self) -> bool {
        !self.keys.is_empty() || self.modifiers != Modifiers::default() || self.buttons != 0
    }

    /// A key press or repeat. `name` is the UI's key name, `text` the character it types.
    /// `mac` adds the editing commands Chromium expects with Command there.
    ///
    /// At `if mods.ctrl && mods.alt && text.is_some()`: AltGr arrives as Ctrl+Alt with the composed
    /// character: it is plain text.
    ///
    /// At `if name == "enter" && !chorded`: Enter has to produce a character for forms to submit.
    pub fn key_down(
        &mut self,
        name: &str,
        text: Option<&str>,
        mut mods: Modifiers,
        repeat: bool,
        mac: bool,
    ) -> Vec<Command> {
        let text = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
        if mods.ctrl && mods.alt && text.is_some() {
            (mods.ctrl, mods.alt) = (false, false);
        }
        let chorded = mods.ctrl || mods.alt || mods.meta;
        let bits = mods.bits();
        let (down, up) = if let Some((key, code, vk)) = named_key(name) {
            let mut down = key_params("rawKeyDown", key, code, vk, bits);
            if name == "enter" && !chorded {
                down["type"] = json!("keyDown");
                down["text"] = json!("\r");
            }
            (down, key_params("keyUp", key, code, vk, bits))
        } else {
            let typed = match text {
                Some(t) => t,
                None if name == "space" => " ",
                None if name.chars().count() == 1 => name,
                None => return Vec::new(),
            };
            let base = if name == "space" { " " } else { name };
            let (code, vk) = match base.chars().next() {
                Some(c) if c.is_ascii_alphabetic() => (
                    format!("Key{}", c.to_ascii_uppercase()),
                    u32::from(c.to_ascii_uppercase()),
                ),
                Some(c) if c.is_ascii_digit() => (format!("Digit{c}"), u32::from(c)),
                Some(' ') => ("Space".to_owned(), 32),
                _ => (String::new(), 0),
            };
            let kind = if chorded { "rawKeyDown" } else { "keyDown" };
            let mut down = key_params(kind, typed, &code, vk, bits);
            if !chorded {
                down["text"] = json!(typed);
                down["unmodifiedText"] = json!(typed);
            } else if mac && mods.meta {
                let edit = match (name, mods.shift) {
                    ("a", _) => Some("selectAll"),
                    ("c", _) => Some("copy"),
                    ("x", _) => Some("cut"),
                    ("z", false) => Some("undo"),
                    ("z", true) => Some("redo"),
                    _ => None,
                };
                if let Some(edit) = edit {
                    down["commands"] = json!([edit]);
                }
            }
            (down, key_params("keyUp", typed, &code, vk, bits))
        };
        let mut down = down;
        if repeat {
            down["autoRepeat"] = json!(true);
        }
        self.keys.insert(name.to_owned(), up);
        vec![command(KEY, down)]
    }

    /// The release of a key this state pressed; anything else is ignored.
    pub fn key_up(&mut self, name: &str) -> Vec<Command> {
        self.keys
            .remove(name)
            .map(|up| vec![command(KEY, up)])
            .unwrap_or_default()
    }

    /// Presses and releases the modifier keys that changed.
    pub fn modifiers_changed(&mut self, now: Modifiers) -> Vec<Command> {
        let old = std::mem::replace(&mut self.modifiers, now);
        [
            (old.alt, now.alt, "Alt", "AltLeft", 18),
            (old.ctrl, now.ctrl, "Control", "ControlLeft", 17),
            (old.meta, now.meta, "Meta", "MetaLeft", 91),
            (old.shift, now.shift, "Shift", "ShiftLeft", 16),
        ]
        .into_iter()
        .filter(|(was, is, ..)| was != is)
        .map(|(_, is, key, code, vk)| {
            let kind = if is { "rawKeyDown" } else { "keyUp" };
            command(KEY, key_params(kind, key, code, vk, now.bits()))
        })
        .collect()
    }

    /// Text put into the focused element as typed (paste), cut at [`MAX_PASTE`].
    pub fn insert_text(text: &str) -> Vec<Command> {
        let mut end = text.len().min(MAX_PASTE);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end == 0 {
            return Vec::new();
        }
        vec![command("Input.insertText", json!({ "text": &text[..end] }))]
    }

    fn mouse(&self, kind: &str, button: &str, mods: Modifiers, clicks: usize) -> Command {
        command(
            MOUSE,
            json!({
                "type": kind, "x": self.at.0, "y": self.at.1, "button": button,
                "buttons": self.buttons, "modifiers": mods.bits(), "clickCount": clicks,
            }),
        )
    }

    pub fn mouse_down(
        &mut self,
        button: Button,
        at: (f64, f64),
        mods: Modifiers,
        clicks: usize,
    ) -> Vec<Command> {
        self.at = at;
        self.buttons |= button.bit();
        vec![self.mouse("mousePressed", button.name(), mods, clicks)]
    }

    pub fn mouse_move(&mut self, at: (f64, f64), mods: Modifiers) -> Vec<Command> {
        self.at = at;
        let held = [Button::Left, Button::Right, Button::Middle]
            .into_iter()
            .find(|b| self.buttons & b.bit() != 0);
        vec![self.mouse("mouseMoved", held.map_or("none", Button::name), mods, 0)]
    }

    /// The release of a button this state pressed; anything else is ignored.
    pub fn mouse_up(
        &mut self,
        button: Button,
        at: (f64, f64),
        mods: Modifiers,
        clicks: usize,
    ) -> Vec<Command> {
        if self.buttons & button.bit() == 0 {
            return Vec::new();
        }
        self.at = at;
        self.buttons &= !button.bit();
        vec![self.mouse("mouseReleased", button.name(), mods, clicks)]
    }

    /// Wheel deltas in CSS pixels, positive down and right.
    pub fn wheel(&mut self, at: (f64, f64), dx: f64, dy: f64, mods: Modifiers) -> Vec<Command> {
        self.at = at;
        vec![command(
            MOUSE,
            json!({
                "type": "mouseWheel", "x": at.0, "y": at.1, "deltaX": dx, "deltaY": dy,
                "modifiers": mods.bits(),
            }),
        )]
    }

    /// Releases everything held: buttons, keys, then modifiers.
    pub fn release_all(&mut self) -> Vec<Command> {
        let mut out = Vec::new();
        for button in [Button::Left, Button::Right, Button::Middle] {
            out.extend(self.mouse_up(button, self.at, Modifiers::default(), 1));
        }
        out.extend(
            std::mem::take(&mut self.keys)
                .into_values()
                .map(|up| command(KEY, up)),
        );
        out.extend(self.modifiers_changed(Modifiers::default()));
        out
    }
}
