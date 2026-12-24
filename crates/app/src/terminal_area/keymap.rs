//! The keys the terminal area binds.

use super::*;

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
    ]);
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
