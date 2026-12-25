//! Desktop notifications, the idle alert and sounds.

use gpui::{Context, Div, SharedString, div, prelude::*, px};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::Input;

use crate::settings_view::registry::{Control, Part, Section, Setting};
use crate::settings_view::{SettingsView, switch};
use crate::sound::{self, Sound};
use crate::tokens::HIT_TARGET;

impl SettingsView {
    pub fn set_notifications(&mut self, on: bool, when_finished: bool, cx: &mut Context<Self>) {
        self.notifications = on;
        self.notify_when_finished = when_finished;
        cx.notify();
    }

    pub fn set_sound(&mut self, sound: Option<Sound>, on: bool, cx: &mut Context<Self>) {
        *match sound {
            None => &mut self.sounds,
            Some(Sound::Permission) => &mut self.sound_permission,
            Some(Sound::Idle) => &mut self.sound_idle,
            Some(Sound::Finished) => &mut self.sound_finished,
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
        self.idle_minutes
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    /// One sound's switch and its test button.
    fn sound_row(&self, row: &Setting, sound: Sound, on: bool, cx: &mut Context<Self>) -> Div {
        let check = switch(
            row,
            self.sounds && on,
            self.sounds,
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
                    switch(row, view.notifications, true, cx, |this, on, cx| {
                        this.set_notifications(on, this.notify_when_finished, cx);
                    })
                },
                store: |view, s, _, _| s.notifications = view.notifications,
                reset: Some(|view, s, _, cx| {
                    view.set_notifications(s.notifications, view.notify_when_finished, cx);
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
                        view.notifications && view.notify_when_finished,
                        view.notifications,
                        cx,
                        |this, on, cx| this.set_notifications(this.notifications, on, cx),
                    )
                },
                store: |view, s, _, _| s.notify_when_finished = view.notify_when_finished,
                reset: Some(|view, s, _, cx| {
                    view.set_notifications(view.notifications, s.notify_when_finished, cx);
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
                draw: |view, _, _| div().w(px(120.0)).child(Input::new(&view.idle_minutes)),
                store: |view, s, errors, cx| match view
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
                    view.idle_minutes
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
                    switch(row, view.sounds, true, cx, |this, on, cx| {
                        this.set_sound(None, on, cx);
                    })
                },
                store: |view, s, _, _| s.sounds = view.sounds,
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
                    view.sound_row(row, Sound::Permission, view.sound_permission, cx)
                },
                store: |view, s, _, _| s.sound_permission = view.sound_permission,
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
                draw: |view, row, cx| view.sound_row(row, Sound::Idle, view.sound_idle, cx),
                store: |view, s, _, _| s.sound_idle = view.sound_idle,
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
                draw: |view, row, cx| view.sound_row(row, Sound::Finished, view.sound_finished, cx),
                store: |view, s, _, _| s.sound_finished = view.sound_finished,
                reset: Some(|view, s, _, cx| {
                    view.set_sound(Some(Sound::Finished), s.sound_finished, cx);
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
