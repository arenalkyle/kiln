//! The keys the user can change, one row for each action of [`KEYMAP`].

use std::collections::BTreeMap;

use gpui::{
    App, Context, Div, FocusHandle, Keystroke, SharedString, Subscription, Window, div, prelude::*,
};
use gpui_component::ActiveTheme;
use gpui_component::button::{Button, ButtonVariants};
use kiln_core::shortcuts::{self, Chord, Os};

use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Section, Setting};
use crate::terminal_area::{KEYMAP, effective_keys};
use crate::tokens::{HIT_TARGET, space, text};

/// The headings, in the order of the page.
const GROUPS: [&str; 3] = ["Terminals", "Moving around", "Panels and search"];

/// What the list is doing. Rows are indices into [`KEYMAP`].
enum Mode {
    Idle,
    /// Waiting for the new keys, with why the last ones were refused.
    Capturing {
        row: usize,
        refused: Option<String>,
        _keys: Subscription,
    },
    /// `row` asked for a key that `other` has.
    Clash {
        row: usize,
        chord: Chord,
        other: usize,
    },
}

/// What the page holds for the list until Save.
pub(in crate::settings_view) struct Editor {
    saved: BTreeMap<String, String>,
    mode: Mode,
    /// Has the focus while keys are taken; losing it ends the capture.
    capture: FocusHandle,
}

impl Editor {
    pub fn new(saved: &BTreeMap<String, String>, cx: &mut App) -> Self {
        Self {
            saved: saved.clone(),
            mode: Mode::Idle,
            capture: cx.focus_handle(),
        }
    }
}

fn is_action(name: &str) -> bool {
    KEYMAP.iter().any(|row| row.name == name)
}

impl SettingsView {
    /// Takes the next keys for `row`.
    pub fn change_shortcut(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            view.update(cx, |this, cx| {
                this.take_keys(&event.keystroke, window, cx);
            })
            .ok();
        });
        window.focus(&self.keys.capture, cx);
        self.keys.mode = Mode::Capturing {
            row,
            refused: None,
            _keys: keys,
        };
        cx.notify();
    }

    fn take_keys(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Mode::Capturing { row, .. } = self.keys.mode else {
            return;
        };
        if !self.keys.capture.is_focused(window) {
            self.keys.mode = Mode::Idle;
            cx.notify();
            return;
        }
        cx.stop_propagation();
        let held = stroke.modifiers;
        let chord = Chord {
            ctrl: held.control,
            alt: held.alt,
            shift: held.shift,
            cmd: held.platform,
            key: stroke.key.clone(),
        };
        if chord.key == "escape" && !held.modified() {
            self.keys.mode = Mode::Idle;
        } else if let Some(reason) = shortcuts::refusal(&chord, Os::CURRENT) {
            if let Mode::Capturing { refused, .. } = &mut self.keys.mode {
                *refused = Some(format!(
                    "{} cannot be used: {reason}.",
                    chord.label(Os::CURRENT)
                ));
            }
        } else {
            self.give_shortcut(row, chord);
        }
        cx.notify();
    }

    /// Gives `chord` to `row`, or asks first when another action has it.
    fn give_shortcut(&mut self, row: usize, chord: Chord) {
        let other = effective_keys(&self.keys.saved)
            .iter()
            .enumerate()
            .find(|(i, keys)| *i != row && keys.as_ref() == Some(&chord))
            .map(|(i, _)| i);
        match other {
            Some(other) => self.keys.mode = Mode::Clash { row, chord, other },
            None => {
                let action = &KEYMAP[row];
                shortcuts::set(
                    &mut self.keys.saved,
                    action.name,
                    &chord,
                    &action.default_chord(),
                );
                self.keys.mode = Mode::Idle;
            }
        }
    }

    /// Answers the question of a clash: the two actions change keys.
    pub fn swap_shortcuts(&mut self, cx: &mut Context<Self>) {
        let Mode::Clash { row, chord, other } = std::mem::replace(&mut self.keys.mode, Mode::Idle)
        else {
            return;
        };
        let old = effective_keys(&self.keys.saved).swap_remove(row);
        let (first, second) = (&KEYMAP[row], &KEYMAP[other]);
        shortcuts::set(
            &mut self.keys.saved,
            first.name,
            &chord,
            &first.default_chord(),
        );
        match old {
            Some(old) => shortcuts::set(
                &mut self.keys.saved,
                second.name,
                &old,
                &second.default_chord(),
            ),
            None => {
                self.keys.saved.remove(second.name);
            }
        }
        cx.notify();
    }

    fn keep_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.keys.mode = Mode::Idle;
        cx.notify();
    }

    /// Back to the default keys of one action, asking first when another action has them.
    pub fn reset_shortcut(&mut self, row: usize, cx: &mut Context<Self>) {
        let default = KEYMAP[row].default_chord();
        self.keys.saved.remove(KEYMAP[row].name);
        self.give_shortcut(row, default);
        cx.notify();
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Shortcuts",
    rows: &[Setting {
        key: "shortcuts",
        name: "Shortcuts",
        description: "Press Change, then the new keys; Esc cancels. They work from the moment you \
                      save.",
        default: "The keys Kiln comes with",
        control: Some(Control {
            labelled: false,
            draw: draw_shortcuts,
            store: |view, s, _, _| {
                s.shortcuts.retain(|name, _| !is_action(name));
                let ours = view.keys.saved.iter().filter(|(name, _)| is_action(name));
                s.shortcuts
                    .extend(ours.map(|(name, keys)| (name.clone(), keys.clone())));
            },
            reset: Some(|view, s, _, cx| {
                view.keys.saved.retain(|name, _| !is_action(name));
                let theirs = s.shortcuts.iter().filter(|(name, _)| is_action(name));
                view.keys
                    .saved
                    .extend(theirs.map(|(name, keys)| (name.clone(), keys.clone())));
                view.keys.mode = Mode::Idle;
                cx.notify();
            }),
        }),
    }],
};

fn draw_shortcuts(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let keys = effective_keys(&view.keys.saved);
    let mut list = div().flex().flex_col().gap(space::XS);
    for group in GROUPS {
        list = list.child(
            div()
                .pt(space::SM)
                .text_size(text::SMALL)
                .text_color(cx.theme().muted_foreground)
                .child(group),
        );
        for (i, row) in KEYMAP.iter().enumerate().filter(|(_, r)| r.group == group) {
            list = list.child(draw_row(view, i, row.action, keys[i].as_ref(), cx));
        }
    }
    list
}

fn draw_row(
    view: &SettingsView,
    row: usize,
    action: &'static str,
    chord: Option<&Chord>,
    cx: &mut Context<SettingsView>,
) -> Div {
    let muted = cx.theme().muted_foreground;
    let capturing = matches!(&view.keys.mode, Mode::Capturing { row: r, .. } if *r == row);
    let label = if capturing {
        "Press the new keys".to_string()
    } else {
        chord.map_or_else(|| "None".to_string(), |c| c.label(Os::CURRENT))
    };
    let changed = view.keys.saved.contains_key(KEYMAP[row].name);
    let button = |id: &str| {
        Button::new(SharedString::from(format!("{id}-{}", KEYMAP[row].name))).h(HIT_TARGET)
    };
    let mut line = div()
        .flex()
        .items_center()
        .gap(space::SM)
        .min_h(HIT_TARGET)
        .child(div().flex_1().min_w_0().text_size(text::BODY).child(action))
        .child(div().flex_none().text_size(text::SMALL).child(label))
        .child(
            button("change-shortcut")
                .label("Change")
                .accessibility_label(format!("Change the keys of {action}"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.change_shortcut(row, window, cx);
                })),
        );
    if changed {
        line = line.child(
            button("reset-shortcut")
                .ghost()
                .label("Reset")
                .accessibility_label(format!("Reset the keys of {action}"))
                .on_click(cx.listener(move |this, _, _, cx| this.reset_shortcut(row, cx))),
        );
    }
    let mut out = div().flex().flex_col();
    if capturing {
        out = out.track_focus(&view.keys.capture);
    }
    out = out.child(line);
    let note = |message: String| {
        div()
            .text_size(text::SMALL)
            .text_color(muted)
            .child(message)
    };
    match &view.keys.mode {
        Mode::Capturing {
            row: r, refused, ..
        } if *r == row => {
            out = out.children(refused.clone().map(note));
        }
        Mode::Clash {
            row: r,
            chord,
            other,
        } if *r == row => {
            let question = format!(
                "{} is used by \"{}\".",
                chord.label(Os::CURRENT),
                KEYMAP[*other].action
            );
            out = out.child(
                div()
                    .flex()
                    .items_center()
                    .gap(space::SM)
                    .child(note(question))
                    .child(
                        button("swap-shortcut")
                            .label("Swap")
                            .on_click(cx.listener(|this, _, _, cx| this.swap_shortcuts(cx))),
                    )
                    .child(
                        button("keep-shortcut")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.keep_shortcuts(cx))),
                    ),
            );
        }
        _ => {}
    }
    if changed && chord.is_some_and(shortcuts::used_by_programs) {
        out = out.child(note(
            "Programs in a terminal use this key; they will not get it.".to_string(),
        ));
    }
    out
}
