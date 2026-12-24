//! Desktop notifications, the idle alert and sounds.

use gpui::{App, Context, Div, SharedString, div, prelude::*, px};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use kiln_core::Settings;

use crate::settings_view::{SettingsView, Slot};
use crate::sound::{self, Sound};
use crate::tokens::{HIT_TARGET, space};
use crate::ui::field;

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
    fn sound_row(&self, sound: Sound, label: &'static str, cx: &mut Context<Self>) -> Div {
        let on = match sound {
            Sound::Permission => self.sound_permission,
            Sound::Idle => self.sound_idle,
            Sound::Finished => self.sound_finished,
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                Checkbox::new(SharedString::from(format!("sound-{}", sound.name())))
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label(label)
                    .checked(self.sounds && on)
                    .disabled(!self.sounds)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.set_sound(Some(sound), *checked, cx);
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("play-{}", sound.name())))
                    .ghost()
                    .h(HIT_TARGET)
                    .label("Play")
                    .on_click(move |_, _, cx| sound::play(sound, cx)),
            )
    }
}

pub(super) fn render(view: &SettingsView, cx: &mut Context<SettingsView>) -> Vec<(Slot, Div)> {
    vec![
        (
            Slot::Notifications,
            field(
                "Notifications",
                div()
                    .flex()
                    .flex_col()
                    .child(
                        Checkbox::new("notifications")
                            .min_h(HIT_TARGET)
                            .py(space::XS)
                            .label("When Claude needs me")
                            .checked(view.notifications)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let finished = this.notify_when_finished;
                                this.set_notifications(*checked, finished, cx);
                            })),
                    )
                    .child(
                        Checkbox::new("notify-when-finished")
                            .min_h(HIT_TARGET)
                            .py(space::XS)
                            .label("Also when Claude finishes a turn")
                            .checked(view.notifications && view.notify_when_finished)
                            .disabled(!view.notifications)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let on = this.notifications;
                                this.set_notifications(on, *checked, cx);
                            })),
                    ),
                Some(
                    "Desktop notifications for a Claude Session you are not looking at. They name its number and folder only.",
                ),
                None,
                cx,
            ),
        ),
        (
            Slot::IdleAlert,
            field(
                "Idle alert (minutes)",
                div().w(px(120.0)).child(Input::new(&view.idle_minutes)),
                Some(
                    "A Claude Session with no message for this long is marked in the Session bar, with a notification and a sound. 0 turns it off.",
                ),
                view.err("idle_alert_minutes"),
                cx,
            ),
        ),
        (
            Slot::Sounds,
            field(
                "Sounds",
                div()
                    .flex()
                    .flex_col()
                    .child(
                        Checkbox::new("sounds")
                            .min_h(HIT_TARGET)
                            .py(space::XS)
                            .label("Play sounds")
                            .checked(view.sounds)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.set_sound(None, *checked, cx);
                            })),
                    )
                    .child(view.sound_row(
                        Sound::Permission,
                        "Claude needs permission or an answer",
                        cx,
                    ))
                    .child(view.sound_row(Sound::Idle, "Idle alert", cx))
                    .child(view.sound_row(Sound::Finished, "Claude finishes a turn", cx)),
                Some("Also while you are looking at the Session."),
                None,
                cx,
            ),
        ),
    ]
}

pub(super) fn apply(view: &mut SettingsView, s: &mut Settings, cx: &App) {
    s.notifications = view.notifications;
    s.notify_when_finished = view.notify_when_finished;
    s.sounds = view.sounds;
    s.sound_permission = view.sound_permission;
    s.sound_idle = view.sound_idle;
    s.sound_finished = view.sound_finished;
    match view.idle_minutes.read(cx).value().trim().parse::<u32>() {
        Ok(n) => s.idle_alert_minutes = n,
        Err(_) => {
            view.errors.insert(
                "idle_alert_minutes".into(),
                "Enter a whole number of minutes, 0 to turn it off".into(),
            );
        }
    }
}
