//! Keys the user can change: how they are written, which are refused, and which key each action
//! ends up with. Saved in `[shortcuts]` of `settings.toml` (see `docs/FORMATS.md`).

use std::collections::BTreeMap;
use std::fmt;

/// The operating system whose keys are meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    /// The one Kiln runs on.
    pub const CURRENT: Os = if cfg!(target_os = "macos") {
        Os::Mac
    } else if cfg!(windows) {
        Os::Windows
    } else {
        Os::Linux
    };
}

/// One key with its modifiers. `cmd` is the Command, Windows or Super key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
    /// The name of the key in lower case, as `t`, `]` or `pagedown`.
    pub key: String,
}

impl Chord {
    /// Reads `ctrl-shift-t`. `None` when it is not a key with modifiers in front.
    pub fn parse(text: &str) -> Option<Chord> {
        let text = text.to_ascii_lowercase();
        let (modifiers, key) = if text == "-" {
            ("", "-")
        } else if let Some(modifiers) = text.strip_suffix("--") {
            (modifiers, "-")
        } else {
            text.rsplit_once('-').unwrap_or(("", &text))
        };
        if key.is_empty()
            || key.chars().any(|c| c.is_whitespace() || c.is_control())
            || ["ctrl", "alt", "shift", "cmd", "super", "win"].contains(&key)
        {
            return None;
        }
        let mut chord = Chord {
            ctrl: false,
            alt: false,
            shift: false,
            cmd: false,
            key: key.to_string(),
        };
        for modifier in modifiers.split('-').filter(|_| !modifiers.is_empty()) {
            match modifier {
                "ctrl" => chord.ctrl = true,
                "alt" => chord.alt = true,
                "shift" => chord.shift = true,
                "cmd" | "super" | "win" => chord.cmd = true,
                _ => return None,
            }
        }
        Some(chord)
    }

    /// How the page shows it on `os`, as `Ctrl+Shift+T` or `Cmd+T`.
    pub fn label(&self, os: Os) -> String {
        let cmd = match os {
            Os::Windows => "Win",
            Os::Mac => "Cmd",
            Os::Linux => "Super",
        };
        let alt = if os == Os::Mac { "Option" } else { "Alt" };
        let mut parts: Vec<String> = Vec::new();
        if os == Os::Mac && self.cmd {
            parts.push(cmd.into());
        }
        for (on, name) in [(self.ctrl, "Ctrl"), (self.alt, alt), (self.shift, "Shift")] {
            if on {
                parts.push(name.into());
            }
        }
        if os != Os::Mac && self.cmd {
            parts.push(cmd.into());
        }
        parts.push(match self.key.as_str() {
            "pageup" => "PageUp".into(),
            "pagedown" => "PageDown".into(),
            key => {
                let mut chars = key.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        });
        parts.join("+")
    }

    fn only_ctrl(&self) -> bool {
        self.ctrl && !self.alt && !self.shift && !self.cmd
    }

    fn only_cmd(&self) -> bool {
        self.cmd && !self.alt && !self.shift && !self.ctrl
    }
}

/// The form that is saved, `ctrl-alt-shift-cmd-key`.
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [
            (self.ctrl, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
            (self.cmd, "cmd-"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(&self.key)
    }
}

/// Why `chord` cannot be given to an action on `os`; `None` when it can.
pub fn refusal(chord: &Chord, os: Os) -> Option<&'static str> {
    let key = chord.key.as_str();
    let bare = !chord.ctrl && !chord.alt && !chord.cmd;
    let types = key.chars().count() == 1
        || ["space", "enter", "tab", "backspace", "delete", "escape"].contains(&key);
    if bare && types {
        return Some("this key types text");
    }
    if chord.only_ctrl() && ["c", "d", "z"].contains(&key) {
        return Some("programs in a terminal need it to interrupt, end or pause");
    }
    if system_keeps(chord, os) {
        return Some("the system keeps this key");
    }
    if kiln_keeps(chord, os) {
        return Some("Kiln already uses this key and it cannot be changed");
    }
    None
}

fn system_keeps(chord: &Chord, os: Os) -> bool {
    let key = chord.key.as_str();
    let c = chord;
    match os {
        Os::Windows => {
            c.cmd
                || (c.alt && ["tab", "f4", "escape"].contains(&key))
                || (c.ctrl && key == "escape")
                || (c.ctrl && c.alt && key == "delete")
        }
        Os::Linux => {
            c.cmd
                || (c.alt && ["tab", "f4"].contains(&key))
                || (c.ctrl && c.alt && key == "delete")
                || (c.ctrl && c.alt && key.len() > 1 && key.starts_with('f'))
        }
        Os::Mac => {
            (c.cmd && ["tab", "space"].contains(&key))
                || (c.only_cmd() && ["h", "m", "q"].contains(&key))
                || (c.cmd && c.alt && ["h", "escape"].contains(&key))
                || (c.cmd && c.shift && ["3", "4", "5"].contains(&key))
                || (c.only_ctrl() && ["up", "down", "left", "right"].contains(&key))
        }
    }
}

/// Keys of Kiln that are not in the list: Settings, Quit, the Session numbers, quick-open, save and
/// the terminal's copy.
fn kiln_keeps(chord: &Chord, os: Os) -> bool {
    let key = chord.key.as_str();
    let digit = key.len() == 1 && ("1"..="9").contains(&key);
    if os == Os::Mac {
        return chord.only_cmd() && (digit || [",", "p", "s", "c"].contains(&key));
    }
    let ctrl_shift = chord.ctrl && chord.shift && !chord.alt && !chord.cmd;
    (chord.only_ctrl() && (digit || [",", "p", "s", "insert"].contains(&key)))
        || (ctrl_shift && ["p", "c"].contains(&key))
        || (chord.ctrl && chord.shift && chord.alt && key == "q")
}

/// Whether programs in a terminal commonly use the key: a note, not a refusal.
pub fn used_by_programs(chord: &Chord) -> bool {
    let key = chord.key.as_str();
    let function = key.len() > 1 && key.starts_with('f') && key[1..].parse::<u8>().is_ok();
    let moving = [
        "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "insert", "delete",
    ]
    .contains(&key);
    let plain = !chord.ctrl && !chord.alt && !chord.cmd;
    (chord.ctrl && !chord.shift && !chord.cmd && key.len() == 1)
        || (chord.alt && !chord.ctrl && !chord.cmd)
        || (plain && (function || moving))
}

/// The key each action of `defaults` (name and default keys) has, in the same order. A saved key
/// wins over a default: an action whose default another one has taken is left without a key. A
/// saved value that cannot be read or is refused counts as not saved.
pub fn resolve(
    defaults: &[(&str, Chord)],
    saved: &BTreeMap<String, String>,
    os: Os,
) -> Vec<Option<Chord>> {
    let mut taken: Vec<Chord> = Vec::new();
    let changed: Vec<Option<Option<Chord>>> = defaults
        .iter()
        .map(|(name, _)| {
            let chord = saved.get(*name).and_then(|text| Chord::parse(text))?;
            if refusal(&chord, os).is_some() {
                return None;
            }
            if taken.contains(&chord) {
                return Some(None);
            }
            taken.push(chord.clone());
            Some(Some(chord))
        })
        .collect();
    defaults
        .iter()
        .zip(changed)
        .map(|((_, default), changed)| {
            changed.unwrap_or_else(|| (!taken.contains(default)).then(|| default.clone()))
        })
        .collect()
}

/// Notes that action `name` has `chord`; only a difference from the default is kept.
pub fn set(saved: &mut BTreeMap<String, String>, name: &str, chord: &Chord, default: &Chord) {
    if chord == default {
        saved.remove(name);
    } else {
        saved.insert(name.to_string(), chord.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).expect("a chord")
    }

    #[test]
    fn keys_are_read_and_printed_on_the_three_systems() {
        for text in [
            "ctrl-shift-t",
            "shift-cmd-]",
            "ctrl-pagedown",
            "ctrl--",
            "-",
            "f5",
        ] {
            assert_eq!(chord(text).to_string(), text);
        }
        assert_eq!(chord("Shift-Ctrl-T").to_string(), "ctrl-shift-t");
        assert_eq!(chord("super-k"), chord("win-k"));
        for bad in ["", "ctrl-", "ctlr-x", "ctrl-shift", "a b", "x-ctrl-t"] {
            assert_eq!(Chord::parse(bad), None, "{bad}");
        }
        let c = chord("ctrl-alt-shift-pageup");
        assert_eq!(c.label(Os::Windows), "Ctrl+Alt+Shift+PageUp");
        assert_eq!(c.label(Os::Mac), "Ctrl+Option+Shift+PageUp");
        assert_eq!(chord("cmd-shift-t").label(Os::Mac), "Cmd+Shift+T");
        assert_eq!(chord("cmd-left").label(Os::Windows), "Win+Left");
        assert_eq!(chord("cmd-left").label(Os::Linux), "Super+Left");
    }

    #[test]
    fn text_interrupt_and_system_keys_are_refused() {
        for os in [Os::Windows, Os::Mac, Os::Linux] {
            for keys in [
                "a", "shift-a", "enter", "escape", "space", "ctrl-c", "ctrl-d", "ctrl-z",
            ] {
                assert!(refusal(&chord(keys), os).is_some(), "{keys} {os:?}");
            }
            for keys in ["f6", "ctrl-shift-y", "alt-x", "ctrl-r"] {
                assert_eq!(refusal(&chord(keys), os), None, "{keys} {os:?}");
            }
        }
        assert!(refusal(&chord("alt-f4"), Os::Windows).is_some());
        assert!(refusal(&chord("cmd-space"), Os::Mac).is_some());
        assert!(refusal(&chord("ctrl-alt-f2"), Os::Linux).is_some());
        assert!(refusal(&chord("cmd-1"), Os::Mac).is_some());
        assert!(refusal(&chord("ctrl-,"), Os::Linux).is_some());
    }

    #[test]
    fn keys_of_terminal_programs_get_a_note() {
        for keys in ["ctrl-r", "alt-b", "f5", "home"] {
            assert!(used_by_programs(&chord(keys)), "{keys}");
        }
        for keys in ["ctrl-shift-t", "cmd-t", "ctrl-pagedown"] {
            assert!(!used_by_programs(&chord(keys)), "{keys}");
        }
    }

    #[test]
    fn a_saved_key_wins_and_a_swap_keeps_both_working() {
        let defaults = [
            ("one", chord("ctrl-shift-a")),
            ("two", chord("ctrl-shift-b")),
        ];
        let mut saved = BTreeMap::new();
        saved.insert("later".to_string(), "ctrl-shift-x".to_string());
        set(&mut saved, "one", &defaults[1].1, &defaults[0].1);
        let keys = resolve(&defaults, &saved, Os::Linux);
        assert_eq!(keys, [Some(chord("ctrl-shift-b")), None]);

        set(&mut saved, "two", &defaults[0].1, &defaults[1].1);
        let keys = resolve(&defaults, &saved, Os::Linux);
        assert_eq!(
            keys,
            [Some(chord("ctrl-shift-b")), Some(chord("ctrl-shift-a"))]
        );

        set(&mut saved, "one", &defaults[0].1, &defaults[0].1);
        set(&mut saved, "two", &defaults[1].1, &defaults[1].1);
        assert_eq!(saved.keys().collect::<Vec<_>>(), ["later"], "unknown kept");
    }

    #[test]
    fn a_saved_value_that_cannot_be_used_leaves_the_default() {
        let defaults = [("one", chord("ctrl-shift-a"))];
        for text in ["ctrl-c", "nonsense-x", ""] {
            let saved = BTreeMap::from([("one".to_string(), text.to_string())]);
            let keys = resolve(&defaults, &saved, Os::Windows);
            assert_eq!(keys, [Some(chord("ctrl-shift-a"))], "{text}");
        }
    }
}
