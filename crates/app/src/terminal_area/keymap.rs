//! The keys the terminal area binds.

use gpui::Action;

use super::*;

/// Ctrl+1 to Ctrl+9 (macOS Cmd): go to the Session that shows this number.
#[derive(Clone, PartialEq, Eq, Action)]
#[action(namespace = kiln_terminal, no_json)]
pub struct GoToSession(pub u32);

/// Where [`GoToSession`] and its keys work: the terminal area and the Session bar.
const NUMBER_CONTEXTS: [&str; 2] = ["TerminalArea", "SessionBar"];

/// The keys of [`GoToSession`] for 1 to 9, in order: Windows/Linux, then macOS.
const NUMBER_KEYS: [(&str, &str); 9] = [
    ("ctrl-1", "cmd-1"),
    ("ctrl-2", "cmd-2"),
    ("ctrl-3", "cmd-3"),
    ("ctrl-4", "cmd-4"),
    ("ctrl-5", "cmd-5"),
    ("ctrl-6", "cmd-6"),
    ("ctrl-7", "cmd-7"),
    ("ctrl-8", "cmd-8"),
    ("ctrl-9", "cmd-9"),
];

impl TerminalArea {
    /// Shows the terminal that has `number`, in the pane, tab and window it is in. Nothing when
    /// no terminal has it.
    pub fn go_to_session(&mut self, number: u32, cx: &mut Context<Self>) {
        let found = self.numbers.list().into_iter().find(|(n, _)| *n == number);
        if let Some((_, terminal)) = found {
            self.activate(terminal, cx);
            self.raise_window_of(terminal, cx);
        }
    }
}

#[cfg(target_os = "macos")]
const MAC: bool = true;

#[cfg(not(target_os = "macos"))]
const MAC: bool = false;

/// One row of the keymap: action, Windows/Linux keys, macOS keys.
pub struct KeyRow {
    /// Documentation column (shown by tests on failure).
    #[allow(dead_code)]
    pub action: &'static str,
    pub other: &'static str,
    pub mac: &'static str,
}

/// The terminal keymap (also documented in `crates/app/README.md` and `MANUAL-CHECKS.md`).
pub const KEYMAP: &[KeyRow] = &[
    KeyRow {
        action: "New shell (in the focused terminal's folder)",
        other: "ctrl-shift-t",
        mac: "cmd-t",
    },
    KeyRow {
        action: "Close tab",
        other: "ctrl-shift-w",
        mac: "cmd-w",
    },
    KeyRow {
        action: "Close pane (and its tabs)",
        other: "ctrl-shift-q",
        mac: "cmd-shift-w",
    },
    KeyRow {
        action: "Split right",
        other: "ctrl-shift-d",
        mac: "cmd-d",
    },
    KeyRow {
        action: "Split down",
        other: "ctrl-shift-e",
        mac: "cmd-shift-d",
    },
    KeyRow {
        action: "Focus pane left",
        other: "alt-shift-left",
        mac: "cmd-alt-left",
    },
    KeyRow {
        action: "Focus pane right",
        other: "alt-shift-right",
        mac: "cmd-alt-right",
    },
    KeyRow {
        action: "Focus pane up",
        other: "alt-shift-up",
        mac: "cmd-alt-up",
    },
    KeyRow {
        action: "Focus pane down",
        other: "alt-shift-down",
        mac: "cmd-alt-down",
    },
    KeyRow {
        action: "Next tab",
        other: "ctrl-pagedown",
        mac: "cmd-shift-]",
    },
    KeyRow {
        action: "Previous tab",
        other: "ctrl-pageup",
        mac: "cmd-shift-[",
    },
    KeyRow {
        action: "Paste",
        other: "ctrl-shift-v",
        mac: "cmd-v",
    },
    KeyRow {
        action: "Detach tab to a new window",
        other: "ctrl-shift-o",
        mac: "cmd-shift-o",
    },
    KeyRow {
        action: "Re-dock tab to the main window",
        other: "ctrl-shift-r",
        mac: "cmd-shift-r",
    },
    KeyRow {
        action: "Show or hide the ticket sidebar",
        other: "ctrl-shift-b",
        mac: "cmd-b",
    },
    KeyRow {
        action: "New ticket (focus quick-create)",
        other: "ctrl-shift-n",
        mac: "cmd-n",
    },
    KeyRow {
        action: "Filter tickets",
        other: "ctrl-shift-l",
        mac: "cmd-shift-f",
    },
    KeyRow {
        action: "Show or hide the diff sidebar",
        other: "ctrl-shift-g",
        mac: "cmd-shift-g",
    },
    KeyRow {
        action: "Search past Sessions",
        other: "ctrl-shift-s",
        mac: "cmd-shift-s",
    },
    KeyRow {
        action: "Maximise the pane, or bring the split back",
        other: "ctrl-shift-m",
        mac: "cmd-shift-m",
    },
    KeyRow {
        action: "Find in terminal",
        other: "ctrl-shift-f",
        mac: "cmd-f",
    },
    KeyRow {
        action: "Focus the Session bar",
        other: "ctrl-shift-j",
        mac: "cmd-shift-j",
    },
];

/// Registers the terminal key bindings. Call once at startup.
///
/// At `let by = |action: &str|`: Rows added later are looked up by action, so their place can't
/// matter.
pub fn bind_keys(cx: &mut App) {
    crate::file_view::bind_keys(cx);
    crate::close_prompt::bind_keys(cx);
    let k = |row: usize| {
        let r = &KEYMAP[row];
        if MAC { r.mac } else { r.other }
    };
    let by = |action: &str| {
        let row = KEYMAP.iter().position(|r| r.action == action);
        k(row.expect("action is in KEYMAP"))
    };
    let area = Some("TerminalArea");
    let app = Some("KilnApp");
    cx.bind_keys([
        KeyBinding::new(k(0), NewTab, area),
        KeyBinding::new(k(1), CloseTab, area),
        KeyBinding::new(k(2), ClosePane, area),
        KeyBinding::new(k(3), SplitRight, area),
        KeyBinding::new(k(4), SplitDown, area),
        KeyBinding::new(k(5), FocusLeft, area),
        KeyBinding::new(k(6), FocusRight, area),
        KeyBinding::new(k(7), FocusUp, area),
        KeyBinding::new(k(8), FocusDown, area),
        KeyBinding::new(k(9), NextTab, area),
        KeyBinding::new(k(10), PrevTab, area),
        KeyBinding::new(k(11), crate::terminal_view::Paste, Some("Terminal")),
        KeyBinding::new(k(12), DetachTab, area),
        KeyBinding::new(k(13), RedockTab, area),
        KeyBinding::new(k(14), crate::sidebar::ToggleSidebar, app),
        KeyBinding::new(k(15), crate::sidebar::FocusQuickCreate, app),
        KeyBinding::new(k(16), crate::sidebar::FocusFilter, app),
        KeyBinding::new(k(17), crate::diff_sidebar::ToggleDiffPanel, app),
        KeyBinding::new(
            by("Maximise the pane, or bring the split back"),
            MaximisePane,
            area,
        ),
        KeyBinding::new(
            by("Find in terminal"),
            crate::find_bar::Find,
            Some("FindScope"),
        ),
        KeyBinding::new("tab", crate::terminal_view::SendTab, Some("Terminal")),
        KeyBinding::new(
            "shift-tab",
            crate::terminal_view::SendBackTab,
            Some("Terminal"),
        ),
        KeyBinding::new(by("Focus the Session bar"), FocusSessionBar, area),
    ]);
    for context in NUMBER_CONTEXTS {
        cx.bind_keys((1..).zip(NUMBER_KEYS).map(|(n, (other, mac))| {
            let key = if MAC { mac } else { other };
            KeyBinding::new(key, GoToSession(n), Some(context))
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_parses_and_has_no_duplicates() {
        for pick in [|r: &KeyRow| r.other, |r: &KeyRow| r.mac] {
            let mut seen = std::collections::HashSet::new();
            for row in KEYMAP {
                let keys = pick(row);
                assert!(
                    gpui::Keystroke::parse(keys).is_ok(),
                    "{}: bad keystroke {keys}",
                    row.action
                );
                assert!(
                    seen.insert(keys),
                    "{}: duplicate binding {keys}",
                    row.action
                );
            }
        }
    }

    #[test]
    fn ctrl_or_cmd_with_a_digit_goes_to_a_session() {
        for (n, (other, mac)) in (1..).zip(NUMBER_KEYS) {
            assert_eq!((other, mac), (&*format!("ctrl-{n}"), &*format!("cmd-{n}")));
            for keys in [other, mac] {
                assert!(gpui::Keystroke::parse(keys).is_ok(), "{keys}");
            }
        }
    }

    #[test]
    fn the_session_bar_has_a_shortcut() {
        let row = KEYMAP.iter().find(|r| r.action == "Focus the Session bar");
        let row = row.expect("a row");
        assert_eq!((row.other, row.mac), ("ctrl-shift-j", "cmd-shift-j"));
    }

    #[test]
    fn plain_ctrl_is_left_to_the_shell() {
        for row in KEYMAP {
            let k = row.other;
            assert!(
                !k.starts_with("ctrl-")
                    || k.starts_with("ctrl-shift-")
                    || k.starts_with("ctrl-page"),
                "{k} would steal a shell key"
            );
        }
    }
}
