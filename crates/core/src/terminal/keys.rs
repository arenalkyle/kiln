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

/// [`encode_key`] for a terminal in which Claude Code may be running: there Shift+Enter is a new
/// line in the prompt. It sends a line feed (Ctrl+J), which Claude Code accepts in every
/// terminal with no setup (<https://code.claude.com/docs/en/terminal-config>) and which passes
/// through ConPTY unchanged. A shell keeps getting a plain Enter.
pub fn encode_terminal_key(
    key: &str,
    key_char: Option<&str>,
    mods: KeyMods,
    app_cursor: bool,
    claude: bool,
) -> Option<Vec<u8>> {
    if claude && key == "enter" && mods.shift && !mods.ctrl && !mods.alt {
        return Some(b"\n".to_vec());
    }
    encode_key(key, key_char, mods, app_cursor)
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

    #[test]
    fn shift_enter_is_a_new_line_only_for_claude() {
        let shift = KeyMods {
            shift: true,
            ..NONE
        };
        let enter = |mods, claude| encode_terminal_key("enter", None, mods, false, claude).unwrap();
        assert_eq!(enter(shift, true), b"\n");
        assert_eq!(enter(shift, false), b"\r");
        assert_eq!(enter(NONE, true), b"\r");
        let ctrl = KeyMods {
            ctrl: true,
            ..shift
        };
        assert_eq!(enter(ctrl, true), b"\r");
        let a = encode_terminal_key("a", Some("A"), shift, false, true).unwrap();
        assert_eq!(a, b"A");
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
