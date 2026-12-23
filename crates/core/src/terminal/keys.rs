//! Keyboard -> pty byte encoding (xterm style), independent of GPUI types.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl KeyMods {
    /// xterm modifier parameter (1 + bitmask), or `None` when unmodified.
    fn param(self) -> Option<u8> {
        let v = (self.shift as u8) + (self.alt as u8) * 2 + (self.ctrl as u8) * 4;
        (v != 0).then_some(v + 1)
    }
}

fn csi(final_byte: char, mods: KeyMods) -> Vec<u8> {
    match mods.param() {
        Some(p) => format!("\x1b[1;{p}{final_byte}").into_bytes(),
        None => format!("\x1b[{final_byte}").into_bytes(),
    }
}

fn tilde(n: u8, mods: KeyMods) -> Vec<u8> {
    match mods.param() {
        Some(p) => format!("\x1b[{n};{p}~").into_bytes(),
        None => format!("\x1b[{n}~").into_bytes(),
    }
}

/// What a terminal is doing, as far as the encoding of a key depends on it.
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyContext {
    pub app_cursor: bool,
    pub alt_screen: bool,
    /// Claude Code runs in the terminal.
    pub claude: bool,
    pub windows: bool,
}

/// [`encode_key`] with what depends on the program:
///
/// - Claude Code: Shift+Enter is a new line in the prompt. It sends a line feed (Ctrl+J), which
///   Claude Code accepts in every terminal with no setup
///   (<https://code.claude.com/docs/en/terminal-config>) and which passes through ConPTY. A shell
///   keeps getting a plain Enter.
/// - Ctrl+Backspace deletes a word. On Windows `^H` does that; elsewhere Claude Code and shells
///   read `^H` as Backspace, so they get Alt+Backspace. Full-screen programs keep `^H`.
pub fn encode_terminal_key(
    key: &str,
    key_char: Option<&str>,
    mods: KeyMods,
    ctx: KeyContext,
) -> Option<Vec<u8>> {
    let plain = !mods.ctrl && !mods.alt;
    if ctx.claude && key == "enter" && mods.shift && plain {
        return Some(b"\n".to_vec());
    }
    if key == "backspace" && mods.ctrl && !ctx.windows && (ctx.claude || !ctx.alt_screen) {
        return Some(vec![0x1b, 0x7f]);
    }
    encode_key(key, key_char, mods, ctx.app_cursor)
}

/// A key that works the clipboard instead of reaching the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKey {
    Copy,
    Paste,
}

/// macOS: Cmd+C and Cmd+V, and Ctrl stays the program's. Elsewhere: Ctrl+C copies while there
/// is a selection (else it is the interrupt), Ctrl+V pastes, as do Ctrl+Shift+C / V,
/// Ctrl+Insert and Shift+Insert. `cmd` is the platform key.
pub fn clipboard_key(
    key: &str,
    mods: KeyMods,
    cmd: bool,
    mac: bool,
    selection: bool,
) -> Option<ClipKey> {
    let KeyMods { ctrl, alt, shift } = mods;
    if alt {
        return None;
    }
    if mac {
        return match key {
            "c" if cmd && !ctrl && selection => Some(ClipKey::Copy),
            "v" if cmd && !ctrl => Some(ClipKey::Paste),
            _ => None,
        };
    }
    if cmd {
        return None;
    }
    match key {
        // With Shift it never interrupts, selection or not.
        "c" if ctrl && (shift || selection) => Some(ClipKey::Copy),
        "v" if ctrl => Some(ClipKey::Paste),
        "insert" if ctrl && !shift => Some(ClipKey::Copy),
        "insert" if shift && !ctrl => Some(ClipKey::Paste),
        _ => None,
    }
}

/// The key that makes Claude Code take an image off the clipboard: Alt+V on Windows, Ctrl+V
/// elsewhere (<https://code.claude.com/docs/en/interactive-mode>).
pub fn image_paste_key(windows: bool) -> &'static [u8] {
    if windows { b"\x1bv" } else { b"\x16" }
}

/// The bytes of a paste, without control characters other than tab and line breaks: a stray
/// escape reads as a key, and could end the paste early. In brackets when the program asked for them. Line breaks are Enter,
/// except to Claude Code without brackets, where they are line feeds so that a paste never
/// submits.
pub fn paste_bytes(text: &str, bracketed: bool, claude: bool) -> Vec<u8> {
    let newline = if claude && !bracketed { "\n" } else { "\r" };
    let text: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let body = text.replace("\r\n", "\n").replace(['\r', '\n'], newline);
    if bracketed {
        format!("\x1b[200~{body}\x1b[201~").into_bytes()
    } else {
        body.into_bytes()
    }
}

/// `key` is GPUI's key name (`"enter"`, `"a"`, ...), `key_char` the typed text.
pub fn encode_key(
    key: &str,
    key_char: Option<&str>,
    mods: KeyMods,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    let arrow = |c: char| {
        if app_cursor && mods.param().is_none() {
            format!("\x1bO{c}").into_bytes()
        } else {
            csi(c, mods)
        }
    };
    let out = match key {
        "enter" => b"\r".to_vec(),
        "backspace" => {
            if mods.ctrl {
                vec![0x08]
            } else if mods.alt {
                vec![0x1b, 0x7f]
            } else {
                vec![0x7f]
            }
        }
        "tab" => {
            if mods.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        "escape" => vec![0x1b],
        "up" => arrow('A'),
        "down" => arrow('B'),
        "right" => arrow('C'),
        "left" => arrow('D'),
        "home" => csi('H', mods),
        "end" => csi('F', mods),
        "pageup" => tilde(5, mods),
        "pagedown" => tilde(6, mods),
        "insert" => tilde(2, mods),
        "delete" => tilde(3, mods),
        "f1" | "f2" | "f3" | "f4" => {
            let c = (b'P' + (key.as_bytes()[1] - b'1')) as char;
            match mods.param() {
                Some(p) => format!("\x1b[1;{p}{c}").into_bytes(),
                None => format!("\x1bO{c}").into_bytes(),
            }
        }
        "f5" => tilde(15, mods),
        "f6" => tilde(17, mods),
        "f7" => tilde(18, mods),
        "f8" => tilde(19, mods),
        "f9" => tilde(20, mods),
        "f10" => tilde(21, mods),
        "f11" => tilde(23, mods),
        "f12" => tilde(24, mods),
        "space" if mods.ctrl => vec![0],
        _ => {
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                // Unnamed multi-char key: fall back to the typed text.
                return key_char
                    .filter(|s| !s.is_empty())
                    .map(|s| s.as_bytes().to_vec());
            };
            if mods.ctrl && c.is_ascii() {
                let b = match c.to_ascii_lowercase() {
                    c @ 'a'..='z' => c as u8 - b'a' + 1,
                    '[' | '3' => 0x1b,
                    '\\' | '4' => 0x1c,
                    ']' | '5' => 0x1d,
                    '^' | '6' => 0x1e,
                    '_' | '-' | '7' => 0x1f,
                    '@' | '2' | ' ' => 0,
                    _ => return None,
                };
                let mut v = Vec::new();
                if mods.alt {
                    v.push(0x1b);
                }
                v.push(b);
                v
            } else {
                let text = key_char
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if mods.shift {
                            c.to_uppercase().collect()
                        } else {
                            c.to_string()
                        }
                    });
                let mut v = Vec::new();
                if mods.alt {
                    v.push(0x1b);
                }
                v.extend_from_slice(text.as_bytes());
                v
            }
        }
    };
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const NONE: KeyMods = KeyMods {
        ctrl: false,
        alt: false,
        shift: false,
    };

    #[test]
    fn basic_keys() {
        assert_eq!(encode_key("enter", None, NONE, false).unwrap(), b"\r");
        assert_eq!(encode_key("backspace", None, NONE, false).unwrap(), [0x7f]);
        assert_eq!(encode_key("escape", None, NONE, false).unwrap(), [0x1b]);
        assert_eq!(encode_key("a", Some("a"), NONE, false).unwrap(), b"a");
        assert_eq!(
            encode_key("é", Some("é"), NONE, false).unwrap(),
            "é".as_bytes()
        );
    }

    const SHIFT: KeyMods = KeyMods {
        shift: true,
        ..NONE
    };
    const CTRL: KeyMods = KeyMods { ctrl: true, ..NONE };
    const CTRL_SHIFT: KeyMods = KeyMods {
        shift: true,
        ..CTRL
    };

    #[test]
    fn shift_enter_is_a_new_line_only_for_claude() {
        let enter = |mods, claude| {
            let ctx = KeyContext {
                claude,
                ..KeyContext::default()
            };
            encode_terminal_key("enter", None, mods, ctx).unwrap()
        };
        assert_eq!(enter(SHIFT, true), b"\n");
        assert_eq!(enter(SHIFT, false), b"\r");
        assert_eq!(enter(NONE, true), b"\r");
        assert_eq!(enter(CTRL_SHIFT, true), b"\r");
    }

    #[test]
    fn ctrl_backspace_deletes_a_word_on_every_platform() {
        let send = |windows, claude, alt_screen| {
            let ctx = KeyContext {
                windows,
                claude,
                alt_screen,
                app_cursor: false,
            };
            encode_terminal_key("backspace", None, CTRL, ctx).unwrap()
        };
        assert_eq!(send(true, true, false), [0x08]);
        assert_eq!(send(false, false, false), [0x1b, 0x7f]);
        assert_eq!(send(false, true, true), [0x1b, 0x7f]);
        assert_eq!(send(false, false, true), [0x08], "an editor keeps ^H");
    }

    #[test]
    fn word_keys_and_shift_tab_reach_the_program() {
        let send = |key, mods| encode_key(key, None, mods, false).unwrap();
        assert_eq!(send("left", CTRL), b"\x1b[1;5D");
        assert_eq!(send("right", CTRL), b"\x1b[1;5C");
        assert_eq!(send("delete", CTRL), b"\x1b[3;5~");
        assert_eq!(send("home", NONE), b"\x1b[H");
        assert_eq!(send("end", NONE), b"\x1b[F");
        assert_eq!(send("tab", SHIFT), b"\x1b[Z");
    }

    #[test]
    fn ctrl_c_copies_only_with_a_selection() {
        let on = |key, mods, selection| clipboard_key(key, mods, false, false, selection);
        assert_eq!(on("c", CTRL, true), Some(ClipKey::Copy));
        assert_eq!(on("c", CTRL, false), None, "the interrupt");
        assert_eq!(on("c", CTRL_SHIFT, false), Some(ClipKey::Copy));
        assert_eq!(on("v", CTRL, false), Some(ClipKey::Paste));
        assert_eq!(on("v", CTRL_SHIFT, false), Some(ClipKey::Paste));
        assert_eq!(on("insert", CTRL, false), Some(ClipKey::Copy));
        assert_eq!(on("insert", SHIFT, false), Some(ClipKey::Paste));
        assert_eq!(on("insert", NONE, false), None);
        for key in ["a", "z", "d"] {
            assert_eq!(on(key, CTRL, true), None);
        }
        let altgr = KeyMods { alt: true, ..CTRL };
        assert_eq!(on("v", altgr, true), None);
    }

    #[test]
    fn macos_uses_cmd_and_leaves_ctrl_to_the_program() {
        let cmd = |key, selection| clipboard_key(key, NONE, true, true, selection);
        assert_eq!(cmd("c", true), Some(ClipKey::Copy));
        assert_eq!(cmd("v", false), Some(ClipKey::Paste));
        assert_eq!(clipboard_key("c", CTRL, false, true, true), None);
        assert_eq!(clipboard_key("v", CTRL, false, true, true), None);
    }

    #[test]
    fn a_paste_is_one_paste_and_never_submits_to_claude() {
        assert_eq!(paste_bytes("a\r\nb\n", false, false), b"a\rb\r");
        assert_eq!(paste_bytes("a\nb\n", false, true), b"a\nb\n");
        assert_eq!(
            paste_bytes("a\nb\x1b[201~c", true, true),
            b"\x1b[200~a\rb[201~c\x1b[201~"
        );
        assert_eq!(
            paste_bytes("\ta\x1b\x03\x7f\u{9b}\0b 漢👍", false, false),
            "\tab 漢👍".as_bytes()
        );
        assert_eq!(image_paste_key(true), b"\x1bv");
        assert_eq!(image_paste_key(false), [0x16]);
    }

    #[test]
    fn ctrl_keys() {
        let c = KeyMods { ctrl: true, ..NONE };
        assert_eq!(encode_key("c", Some("c"), c, false).unwrap(), [3]);
        assert_eq!(encode_key("d", None, c, false).unwrap(), [4]);
        assert_eq!(encode_key("[", None, c, false).unwrap(), [0x1b]);
    }

    #[test]
    fn arrows_respect_app_cursor_and_mods() {
        assert_eq!(encode_key("up", None, NONE, false).unwrap(), b"\x1b[A");
        assert_eq!(encode_key("up", None, NONE, true).unwrap(), b"\x1bOA");
        let c = KeyMods { ctrl: true, ..NONE };
        assert_eq!(encode_key("left", None, c, true).unwrap(), b"\x1b[1;5D");
    }

    #[test]
    fn alt_prefixes_escape() {
        let a = KeyMods { alt: true, ..NONE };
        assert_eq!(encode_key("b", Some("b"), a, false).unwrap(), b"\x1bb");
    }
}
