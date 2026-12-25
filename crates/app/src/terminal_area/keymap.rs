//! The keys the terminal area binds.

use std::collections::BTreeMap;

use gpui::{Action, KeyBindingContextPredicate};
use kiln_core::shortcuts::{self, Chord, Os};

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

/// One key the user can change.
pub struct KeyRow {
    /// The name it is saved under in `[shortcuts]`; never renamed.
    pub name: &'static str,
    /// The heading it is listed under in Settings.
    pub group: &'static str,
    /// What Settings calls it.
    pub action: &'static str,
    pub other: &'static str,
    pub mac: &'static str,
    pub bound: fn() -> Box<dyn Action>,
    /// Where the key works.
    pub context: &'static str,
}

impl KeyRow {
    /// The keys Kiln comes with on this system.
    pub fn default_chord(&self) -> Chord {
        let keys = if MAC { self.mac } else { self.other };
        Chord::parse(keys).expect("a default key")
    }
}

/// The terminal keymap (also documented in `crates/app/README.md` and `MANUAL-CHECKS.md`).
pub const KEYMAP: &[KeyRow] = &[
    KeyRow {
        name: "new_shell",
        group: "Terminals",
        action: "New shell (in the focused terminal's folder)",
        other: "ctrl-shift-t",
        mac: "cmd-t",
        bound: || Box::new(NewTab),
        context: "TerminalArea",
    },
    KeyRow {
        name: "close_tab",
        group: "Terminals",
        action: "Close tab",
        other: "ctrl-shift-w",
        mac: "cmd-w",
        bound: || Box::new(CloseTab),
        context: "TerminalArea",
    },
    KeyRow {
        name: "close_pane",
        group: "Terminals",
        action: "Close pane (and its tabs)",
        other: "ctrl-shift-q",
        mac: "cmd-shift-w",
        bound: || Box::new(ClosePane),
        context: "TerminalArea",
    },
    KeyRow {
        name: "split_right",
        group: "Terminals",
        action: "Split right",
        other: "ctrl-shift-d",
        mac: "cmd-d",
        bound: || Box::new(SplitRight),
        context: "TerminalArea",
    },
    KeyRow {
        name: "split_down",
        group: "Terminals",
        action: "Split down",
        other: "ctrl-shift-e",
        mac: "cmd-shift-d",
        bound: || Box::new(SplitDown),
        context: "TerminalArea",
    },
    KeyRow {
        name: "focus_left",
        group: "Moving around",
        action: "Focus pane left",
        other: "alt-shift-left",
        mac: "cmd-alt-left",
        bound: || Box::new(FocusLeft),
        context: "TerminalArea",
    },
    KeyRow {
        name: "focus_right",
        group: "Moving around",
        action: "Focus pane right",
        other: "alt-shift-right",
        mac: "cmd-alt-right",
        bound: || Box::new(FocusRight),
        context: "TerminalArea",
    },
    KeyRow {
        name: "focus_up",
        group: "Moving around",
        action: "Focus pane up",
        other: "alt-shift-up",
        mac: "cmd-alt-up",
        bound: || Box::new(FocusUp),
        context: "TerminalArea",
    },
    KeyRow {
        name: "focus_down",
        group: "Moving around",
        action: "Focus pane down",
        other: "alt-shift-down",
        mac: "cmd-alt-down",
        bound: || Box::new(FocusDown),
        context: "TerminalArea",
    },
    KeyRow {
        name: "next_tab",
        group: "Moving around",
        action: "Next tab",
        other: "ctrl-pagedown",
        mac: "cmd-shift-]",
        bound: || Box::new(NextTab),
        context: "TerminalArea",
    },
    KeyRow {
        name: "previous_tab",
        group: "Moving around",
        action: "Previous tab",
        other: "ctrl-pageup",
        mac: "cmd-shift-[",
        bound: || Box::new(PrevTab),
        context: "TerminalArea",
    },
    KeyRow {
        name: "paste",
        group: "Terminals",
        action: "Paste",
        other: "ctrl-shift-v",
        mac: "cmd-v",
        bound: || Box::new(crate::terminal_view::Paste),
        context: "Terminal",
    },
    KeyRow {
        name: "detach_tab",
        group: "Terminals",
        action: "Detach tab to a new window",
        other: "ctrl-shift-o",
        mac: "cmd-shift-o",
        bound: || Box::new(DetachTab),
        context: "TerminalArea",
    },
    KeyRow {
        name: "redock_tab",
        group: "Terminals",
        action: "Re-dock tab to the main window",
        other: "ctrl-shift-r",
        mac: "cmd-shift-r",
        bound: || Box::new(RedockTab),
        context: "TerminalArea",
    },
    KeyRow {
        name: "toggle_ticket_sidebar",
        group: "Panels and search",
        action: "Show or hide the ticket sidebar",
        other: "ctrl-shift-b",
        mac: "cmd-b",
        bound: || Box::new(crate::sidebar::ToggleSidebar),
        context: "KilnApp",
    },
    KeyRow {
        name: "new_ticket",
        group: "Panels and search",
        action: "New ticket (focus quick-create)",
        other: "ctrl-shift-n",
        mac: "cmd-n",
        bound: || Box::new(crate::sidebar::FocusQuickCreate),
        context: "KilnApp",
    },
    KeyRow {
        name: "filter_tickets",
        group: "Panels and search",
        action: "Filter tickets",
        other: "ctrl-shift-l",
        mac: "cmd-shift-f",
        bound: || Box::new(crate::sidebar::FocusFilter),
        context: "KilnApp",
    },
    KeyRow {
        name: "toggle_diff_sidebar",
        group: "Panels and search",
        action: "Show or hide the diff sidebar",
        other: "ctrl-shift-g",
        mac: "cmd-shift-g",
        bound: || Box::new(crate::diff_sidebar::ToggleDiffPanel),
        context: "KilnApp",
    },
    KeyRow {
        name: "search_sessions",
        group: "Panels and search",
        action: "Search past Sessions",
        other: "ctrl-shift-s",
        mac: "cmd-shift-s",
        bound: || Box::new(crate::search_panel::OpenSearch),
        context: "TerminalArea",
    },
    KeyRow {
        name: "maximise_pane",
        group: "Terminals",
        action: "Maximise the pane, or bring the split back",
        other: "ctrl-shift-m",
        mac: "cmd-shift-m",
        bound: || Box::new(MaximisePane),
        context: "TerminalArea",
    },
    KeyRow {
        name: "find",
        group: "Terminals",
        action: "Find in terminal",
        other: "ctrl-shift-f",
        mac: "cmd-f",
        bound: || Box::new(crate::find_bar::Find),
        context: "FindScope",
    },
    KeyRow {
        name: "focus_session_bar",
        group: "Moving around",
        action: "Focus the Session bar",
        other: "ctrl-shift-j",
        mac: "cmd-shift-j",
        bound: || Box::new(FocusSessionBar),
        context: "TerminalArea",
    },
    KeyRow {
        name: "open_start_box",
        group: "Terminals",
        action: "Open the start box",
        other: "ctrl-shift-k",
        mac: "cmd-shift-k",
        bound: || Box::new(OpenStartBox),
        context: "TerminalArea",
    },
];

/// Registers the terminal key bindings. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    crate::file_view::bind_keys(cx);
    crate::close_prompt::bind_keys(cx);
    crate::start_box::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new("tab", crate::terminal_view::SendTab, Some("Terminal")),
        KeyBinding::new(
            "shift-tab",
            crate::terminal_view::SendBackTab,
            Some("Terminal"),
        ),
    ]);
    for context in NUMBER_CONTEXTS {
        cx.bind_keys((1..).zip(NUMBER_KEYS).map(|(n, (other, mac))| {
            let key = if MAC { mac } else { other };
            KeyBinding::new(key, GoToSession(n), Some(context))
        }));
    }
    apply_shortcuts(cx, &BTreeMap::new());
}

/// The keys every row of [`KEYMAP`] has with these saved ones, in its order.
pub fn effective_keys(saved: &BTreeMap<String, String>) -> Vec<Option<Chord>> {
    let defaults: Vec<(&str, Chord)> = KEYMAP
        .iter()
        .map(|row| (row.name, row.default_chord()))
        .collect();
    shortcuts::resolve(&defaults, saved, Os::CURRENT)
}

/// Binds the keys of [`KEYMAP`] anew, with what the user saved. Every other binding stays.
pub fn apply_shortcuts(cx: &mut App, saved: &BTreeMap<String, String>) {
    let ours: Vec<Box<dyn Action>> = KEYMAP.iter().map(|row| (row.bound)()).collect();
    let kept: Vec<KeyBinding> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|b| !ours.iter().any(|a| b.action().partial_eq(a.as_ref())))
        .cloned()
        .collect();
    let new: Vec<KeyBinding> = KEYMAP
        .iter()
        .zip(effective_keys(saved))
        .filter_map(|(row, chord)| {
            let context = KeyBindingContextPredicate::parse(row.context).expect("a context");
            let keys = chord?.to_string();
            KeyBinding::load(&keys, (row.bound)(), Some(context.into()), false, None, cx).ok()
        })
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(kept);
    cx.bind_keys(new);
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
    fn every_default_is_allowed_and_names_are_unique() {
        let mut names = std::collections::HashSet::new();
        for row in KEYMAP {
            assert!(names.insert(row.name), "{}", row.name);
            for (keys, os) in [
                (row.other, Os::Windows),
                (row.other, Os::Linux),
                (row.mac, Os::Mac),
            ] {
                let chord = Chord::parse(keys).expect(keys);
                assert_eq!(shortcuts::refusal(&chord, os), None, "{keys} {os:?}");
            }
        }
    }

    /// The action `keys` runs where the focus has these key contexts, outermost first.
    fn runs(cx: &App, keys: &str, contexts: &[&str]) -> Option<String> {
        let keys =
            [gpui::Keystroke::parse_with_os(keys, gpui::OperatingSystem::Linux).expect(keys)];
        let contexts: Vec<gpui::KeyContext> = contexts
            .iter()
            .map(|c| gpui::KeyContext::parse(c).expect("context"))
            .collect();
        let (found, _) = cx
            .key_bindings()
            .borrow()
            .bindings_for_input(&keys, &contexts);
        found.first().map(|b| b.action().name().to_string())
    }

    #[gpui::test]
    fn a_saved_key_wins_in_a_terminal_a_file_tab_and_a_card(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            bind_keys(cx);
            let row = KEYMAP.iter().position(|r| r.name == "maximise_pane");
            let default = KEYMAP[row.expect("a row")].default_chord().to_string();
            let saved = BTreeMap::from([("maximise_pane".into(), "ctrl-shift-y".into())]);
            let places: [&[&str]; 3] = [
                &["KilnApp", "TerminalArea", "FindScope", "Terminal"],
                &["KilnApp", "TerminalArea", "FileView"],
                &["KilnApp", "TerminalArea", "KilnCard KilnCardKeys"],
            ];
            for (n, place) in places.into_iter().enumerate() {
                apply_shortcuts(cx, &BTreeMap::new());
                assert_eq!(runs(cx, "ctrl-shift-y", place), None);
                apply_shortcuts(cx, &saved);
                let new = runs(cx, "ctrl-shift-y", place).expect("bound");
                assert!(new.ends_with("MaximisePane"), "{new}");
                let old = runs(cx, &default, place);
                assert!(
                    !old.is_some_and(|a| a.ends_with("MaximisePane")),
                    "place {n} keeps the default"
                );
            }
            apply_shortcuts(cx, &BTreeMap::new());
            assert!(runs(cx, &default, places[0]).is_some_and(|a| a.ends_with("MaximisePane")));
        });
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
    fn the_start_box_key_is_ctrl_shift_k() {
        let row = KEYMAP.iter().find(|r| r.name == "open_start_box");
        let row = row.expect("a row");
        assert_eq!((row.other, row.mac), ("ctrl-shift-k", "cmd-shift-k"));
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
