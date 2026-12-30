//! Desktop notifications, the idle alert and sounds.

use gpui::{App, Context, Div, Entity, SharedString, Window, div, prelude::*, px};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use kiln_core::Settings;
use kiln_core::patterns::{self, HiddenWarnings};

use crate::settings_view::registry::{Control, Errors, Part, Section, Setting};
use crate::settings_view::{SettingsView, switch};
use crate::sound::{self, Sound};
use crate::tokens::{HIT_TARGET, space};
use crate::ui::error_text;

pub(in crate::settings_view) struct State {
    pub(in crate::settings_view) notifications: bool,
    notify_when_finished: bool,
    pub(in crate::settings_view) idle_minutes: Entity<InputState>,
    pub(in crate::settings_view) sounds: bool,
    sound_permission: bool,
    sound_idle: bool,
    sound_finished: bool,
    /// The patterns of the hidden warnings, one box each.
    patterns: Vec<Entity<InputState>>,
    same_file: bool,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        window: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        let idle_value = s.idle_alert_minutes.to_string();
        Self {
            notifications: s.notifications,
            notify_when_finished: s.notify_when_finished,
            idle_minutes: cx.new(|cx| InputState::new(window, cx).default_value(idle_value)),
            sounds: s.sounds,
            sound_permission: s.sound_permission,
            sound_idle: s.sound_idle,
            sound_finished: s.sound_finished,
            patterns: Vec::new(),
            same_file: s.hidden_warnings.same_file,
        }
    }
}

impl SettingsView {
    pub(in crate::settings_view) fn add_pattern_rows(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for p in self.settings.hidden_warnings.patterns.clone() {
            self.add_pattern(&p, window, cx);
        }
    }

    pub fn add_pattern(&mut self, pattern: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pattern = patterns::shown(pattern);
        let row = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(pattern)
                .placeholder("git checkout *")
        });
        Self::watch(&row, cx);
        self.notifications.patterns.push(row);
        cx.notify();
    }

    pub fn remove_pattern(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.notifications.patterns.len() {
            self.notifications.patterns.remove(i);
        }
        self.errors.clear();
        cx.notify();
    }

    pub fn show_same_file(&mut self, cx: &mut Context<Self>) {
        self.notifications.same_file = false;
        cx.notify();
    }

    pub fn set_notifications(&mut self, on: bool, when_finished: bool, cx: &mut Context<Self>) {
        self.notifications.notifications = on;
        self.notifications.notify_when_finished = when_finished;
        cx.notify();
    }

    pub fn set_sound(&mut self, sound: Option<Sound>, on: bool, cx: &mut Context<Self>) {
        *match sound {
            None => &mut self.notifications.sounds,
            Some(Sound::Permission) => &mut self.notifications.sound_permission,
            Some(Sound::Idle) => &mut self.notifications.sound_idle,
            Some(Sound::Finished) => &mut self.notifications.sound_finished,
        } = on;
        cx.notify();
    }

    #[cfg(test)]
    pub fn set_idle_minutes(
        &mut self,
        value: &str,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let value = value.to_string();
        self.notifications
            .idle_minutes
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    /// One sound's switch and its test button.
    fn sound_row(&self, row: &Setting, sound: Sound, on: bool, cx: &mut Context<Self>) -> Div {
        let check = switch(
            row,
            self.notifications.sounds && on,
            self.notifications.sounds,
            cx,
            move |this, on, cx| this.set_sound(Some(sound), on, cx),
        );
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(check)
            .child(
                Button::new(SharedString::from(format!("play-{}", sound.name())))
                    .ghost()
                    .h(HIT_TARGET)
                    .label("Play")
                    .on_click(move |_, _, cx| sound::play(sound, cx)),
            )
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Notifications and sound",
    rows: &[
        Setting {
            key: "notifications",
            name: "Notify me when Claude needs me",
            description: "Desktop notifications for a Claude Session you are not looking at. They \
                          name its number and folder only.",
            default: "On",
            changes: Part::Notification,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(
                        row,
                        view.notifications.notifications,
                        true,
                        cx,
                        |this, on, cx| {
                            this.set_notifications(on, this.notifications.notify_when_finished, cx);
                        },
                    )
                },
                store: |view, s, _, _| s.notifications = view.notifications.notifications,
                reset: Some(|view, s, _, cx| {
                    view.set_notifications(
                        s.notifications,
                        view.notifications.notify_when_finished,
                        cx,
                    );
                }),
            }),
        },
        Setting {
            key: "notify_when_finished",
            name: "Also notify when Claude finishes a turn",
            description: "Only while notifications are on.",
            default: "On",
            changes: Part::Notification,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(
                        row,
                        view.notifications.notifications && view.notifications.notify_when_finished,
                        view.notifications.notifications,
                        cx,
                        |this, on, cx| {
                            this.set_notifications(this.notifications.notifications, on, cx)
                        },
                    )
                },
                store: |view, s, _, _| {
                    s.notify_when_finished = view.notifications.notify_when_finished
                },
                reset: Some(|view, s, _, cx| {
                    view.set_notifications(
                        view.notifications.notifications,
                        s.notify_when_finished,
                        cx,
                    );
                }),
            }),
        },
        Setting {
            key: "idle_alert_minutes",
            name: "Idle alert (minutes)",
            description: "A Claude Session with no message for this long is marked in the Session \
                          bar, with a notification and a sound. 0 turns it off.",
            default: "50",
            changes: Part::SessionBar,
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| {
                    div()
                        .w(px(120.0))
                        .child(Input::new(&view.notifications.idle_minutes))
                },
                store: |view, s, errors, cx| match view
                    .notifications
                    .idle_minutes
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                {
                    Ok(n) => s.idle_alert_minutes = n,
                    Err(_) => {
                        errors.insert(
                            "idle_alert_minutes".into(),
                            "Enter a whole number of minutes, 0 to turn it off".into(),
                        );
                    }
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.idle_alert_minutes.to_string();
                    view.notifications
                        .idle_minutes
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
        Setting {
            key: "sounds",
            name: "Play sounds",
            description: "Also while you are looking at the Session.",
            default: "On",
            changes: Part::Sound,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(row, view.notifications.sounds, true, cx, |this, on, cx| {
                        this.set_sound(None, on, cx);
                    })
                },
                store: |view, s, _, _| s.sounds = view.notifications.sounds,
                reset: Some(|view, s, _, cx| view.set_sound(None, s.sounds, cx)),
            }),
        },
        Setting {
            key: "sound_permission",
            name: "Sound: Claude needs permission or an answer",
            description: "Played when Claude asks for permission or has a question.",
            default: "On",
            changes: Part::Sound,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    view.sound_row(
                        row,
                        Sound::Permission,
                        view.notifications.sound_permission,
                        cx,
                    )
                },
                store: |view, s, _, _| s.sound_permission = view.notifications.sound_permission,
                reset: Some(|view, s, _, cx| {
                    view.set_sound(Some(Sound::Permission), s.sound_permission, cx);
                }),
            }),
        },
        Setting {
            key: "sound_idle",
            name: "Sound: idle alert",
            description: "Played with the idle alert.",
            default: "On",
            changes: Part::Sound,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    view.sound_row(row, Sound::Idle, view.notifications.sound_idle, cx)
                },
                store: |view, s, _, _| s.sound_idle = view.notifications.sound_idle,
                reset: Some(|view, s, _, cx| {
                    view.set_sound(Some(Sound::Idle), s.sound_idle, cx);
                }),
            }),
        },
        Setting {
            key: "sound_finished",
            name: "Sound: Claude finishes a turn",
            description: "Played when Claude finishes a turn.",
            default: "Off",
            changes: Part::Sound,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    view.sound_row(row, Sound::Finished, view.notifications.sound_finished, cx)
                },
                store: |view, s, _, _| s.sound_finished = view.notifications.sound_finished,
                reset: Some(|view, s, _, cx| {
                    view.set_sound(Some(Sound::Finished), s.sound_finished, cx);
                }),
            }),
        },
        Setting {
            key: "hidden_warnings",
            name: "Hidden warnings",
            description: "Commands matching one of these raise no warning. * stands for any words.",
            default: "None",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: draw_hidden,
                store: store_hidden,
                reset: Some(|view, s, window, cx| {
                    view.notifications.patterns.clear();
                    view.notifications.same_file = s.hidden_warnings.same_file;
                    for p in &s.hidden_warnings.patterns {
                        view.add_pattern(p, window, cx);
                    }
                    cx.notify();
                }),
            }),
        },
        Setting::hidden(
            "muted",
            "Mute",
            "No sound and no desktop notification; the title bar's bell sets it.",
            "Off",
            Part::Sound,
        ),
    ],
};

/// Where the list starts to scroll.
const LIST_HEIGHT: f32 = 200.0;

fn draw_hidden(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let remove = |id: String| {
        Button::new(SharedString::from(id))
            .ghost()
            .h(HIT_TARGET)
            .ml(space::DESTRUCTIVE)
            .label("Remove")
    };
    let mut rows = div()
        .id("hidden-warnings")
        .max_h(px(LIST_HEIGHT))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2();
    if view.notifications.same_file {
        rows = rows.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child("Two Sessions on the same file"))
                .child(remove("remove-same-file".into()).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.keep_row_focus("hidden_warnings", window, cx);
                        this.show_same_file(cx);
                    },
                ))),
        );
    }
    for (i, input) in view.notifications.patterns.iter().enumerate() {
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().child(Input::new(input)))
            .child(remove(format!("remove-pattern-{i}")).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.keep_row_focus("hidden_warnings", window, cx);
                    this.remove_pattern(i, cx);
                },
            )));
        let error = view.err(&format!("hidden:{i}")).map(|e| error_text(e, cx));
        rows = rows.child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .child(row)
                .children(error),
        );
    }
    div().flex().flex_col().gap_2().child(rows).child(
        div().child(
            Button::new("add-pattern")
                .h(HIT_TARGET)
                .label("Add pattern")
                .on_click(cx.listener(|this, _, window, cx| this.add_pattern("", window, cx))),
        ),
    )
}

/// Blank rows are dropped.
fn store_hidden(view: &SettingsView, s: &mut Settings, errors: &mut Errors, cx: &App) {
    let mut hidden = HiddenWarnings {
        patterns: Vec::new(),
        same_file: view.notifications.same_file,
        extra: s.hidden_warnings.extra.clone(),
    };
    for (i, input) in view.notifications.patterns.iter().enumerate() {
        let value = input.read(cx).value();
        if value.trim().is_empty() {
            continue;
        }
        match patterns::check(&value) {
            Ok(pattern) => hidden.patterns.push(pattern.to_owned()),
            Err(why) => {
                errors.insert(format!("hidden:{i}"), why.to_owned());
            }
        }
    }
    s.hidden_warnings = hidden;
}
