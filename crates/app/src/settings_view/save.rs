use std::collections::HashMap;

use gpui::{App, Context, Div, FocusHandle, KeyDownEvent, Window, div, prelude::*, px};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Disableable};
use kiln_core::Settings;
use kiln_core::validate::validate_settings;

use super::registry::{self, Control, Errors, Setting, row_of};
use super::sections::{self, REPOS};
use super::{ROW_WIDTH, SettingsEvent, SettingsView, take_name};
use crate::background::QuitKiln;
use crate::bar_menu::{BarItem, MenuEntry, Toggle};
use crate::motion::wipe_in;
use crate::tokens::{HIT_TARGET, space, text};
use crate::top_bar::name_of;
use crate::ui::error_text;

/// The rows that show on the window before Save.
const LOOK_ROWS: &[&str] = &[
    "theme",
    "terminal_font_size",
    "status_bar_text",
    "status_bar_hidden",
    "panel_sides",
    "top_bar",
];

pub(in crate::settings_view) struct State {
    baseline_errors: HashMap<&'static str, Errors>,
    banner: Option<String>,
    /// Whether the footer is asking about unsaved changes.
    pub(in crate::settings_view) asking: bool,
    pub(in crate::settings_view) keep_editing: FocusHandle,
    #[cfg(test)]
    pub(in crate::settings_view) footer: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
}

impl State {
    pub(in crate::settings_view) fn new(
        _: &Settings,
        _: &mut Window,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        Self {
            baseline_errors: HashMap::new(),
            banner: None,
            asking: false,
            keep_editing: cx.focus_handle(),
            #[cfg(test)]
            footer: Default::default(),
        }
    }
}

impl SettingsView {
    pub(super) fn measure_baseline(&mut self, cx: &App) {
        let mut baseline = self.settings.clone();
        for (row, control) in registry::shown() {
            let mut errors = Errors::new();
            (control.store)(self, &mut baseline, &mut errors, cx);
            self.saving.baseline_errors.insert(row.key, errors);
        }
        self.baseline = baseline;
    }

    pub(crate) fn take_bar_choice(
        &mut self,
        entry: &MenuEntry,
        saved: &Settings,
        cx: &mut Context<Self>,
    ) {
        match entry {
            MenuEntry::Hide(item) | MenuEntry::Show { item, .. } => match *item {
                BarItem::Top(item) => {
                    for list in [
                        &mut self.layout.top_hidden,
                        &mut self.settings.top_bar.hidden,
                        &mut self.baseline.top_bar.hidden,
                    ] {
                        take_name(list, &saved.top_bar.hidden, name_of(item));
                        *list = sections::layout::in_top_order(std::mem::take(list));
                    }
                }
                BarItem::Status(name) => {
                    for list in [
                        &mut self.status_bar.status_hidden,
                        &mut self.settings.status_bar_hidden,
                        &mut self.baseline.status_bar_hidden,
                    ] {
                        take_name(list, &saved.status_bar_hidden, name);
                        *list = sections::status_bar::in_order(std::mem::take(list));
                    }
                }
            },
            MenuEntry::Toggle { setting, .. } => match setting {
                Toggle::Ghosts => {
                    self.ghosts.on = saved.ghosts.on;
                    self.settings.ghosts.on = saved.ghosts.on;
                    self.baseline.ghosts.on = saved.ghosts.on;
                }
                Toggle::Notifications => {
                    self.notifications.notifications = saved.notifications;
                    self.settings.notifications = saved.notifications;
                    self.baseline.notifications = saved.notifications;
                }
                Toggle::Sounds => {
                    self.notifications.sounds = saved.sounds;
                    self.settings.sounds = saved.sounds;
                    self.baseline.sounds = saved.sounds;
                }
                Toggle::ResultCards => {
                    self.tickets.result_cards = saved.result_cards;
                    self.settings.result_cards = saved.result_cards;
                    self.baseline.result_cards = saved.result_cards;
                }
            },
            MenuEntry::Open { .. } | MenuEntry::Separator => {}
        }
        cx.notify();
    }

    /// `saved` with the unsaved look rows of the page on top of it.
    pub(crate) fn previewed(&self, saved: &Settings, cx: &App) -> Settings {
        let mut s = saved.clone();
        for (row, control) in registry::shown() {
            if LOOK_ROWS.contains(&row.key) && self.is_unsaved(row, control, cx) {
                (control.store)(self, &mut s, &mut Errors::new(), cx);
            }
        }
        s
    }

    /// After a save: the controls that differ from `saved` show it, and changes are counted
    /// from there.
    pub(crate) fn take_saved(
        &mut self,
        saved: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings = saved.clone();
        for (_, control) in registry::shown() {
            let Some(reset) = control.reset else {
                continue;
            };
            let mut s = saved.clone();
            let mut errors = Errors::new();
            (control.store)(self, &mut s, &mut errors, cx);
            if s != *saved || !errors.is_empty() {
                reset(self, saved, window, cx);
            }
        }
        self.layout.top_reset = false;
        self.measure_baseline(cx);
        cx.notify();
    }

    /// Takes up what was written beside the open page. An edit made on the page stays.
    pub(crate) fn take_current(
        &mut self,
        current: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ghosts.on == self.baseline.ghosts.on {
            self.ghosts.on = current.ghosts.on;
        }
        self.settings.ghosts.on = current.ghosts.on;
        self.baseline.ghosts.on = current.ghosts.on;
        self.take_models(&current.models, window, cx);
        self.take_top_order(&current.top_bar.order);
        cx.notify();
    }

    /// Validate and save atomically; emits `Saved` on success, shows inline errors otherwise.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.errors.clear();
        self.saving.banner = None;
        let mut s = self.settings.clone();
        let mut errors = Errors::new();

        for (_, control) in registry::shown() {
            (control.store)(self, &mut s, &mut errors, cx);
        }
        for e in validate_settings(&s) {
            match e.field {
                "agent_command" | "done_retention_days" | "terminal_font_size" | REPOS => {
                    errors.entry(e.field.into()).or_insert(e.message);
                }
                "id_prefix" => self.saving.banner = Some(e.to_string()),
                _ => {}
            }
        }
        if let Some(why) = crate::terminal_area::missing_shell(&s.shell) {
            errors.entry("shell".into()).or_insert(why);
        }
        self.errors = errors;

        if self.errors.is_empty() && self.saving.banner.is_none() {
            // Only what the page changed goes over what is current now.
            let disk = Settings::load_from(&self.dirs).ok();
            let draft = s;
            let mut s = disk.clone().unwrap_or_else(|| draft.clone());
            for (row, control) in registry::shown() {
                if self.is_unsaved(row, control, cx) {
                    (control.store)(self, &mut s, &mut Errors::new(), cx);
                }
            }
            // The start box writes these while the page is open; what the page itself changes
            // in them is on disk already.
            if let Some(disk) = &disk {
                s.pinned_folders.clone_from(&disk.pinned_folders);
                s.folder_accounts.clone_from(&disk.folder_accounts);
                s.first_account_name.clone_from(&disk.first_account_name);
                s.first_account_colour
                    .clone_from(&disk.first_account_colour);
                s.first_account_removed = disk.first_account_removed;
                s.hidden_warnings = disk
                    .hidden_warnings
                    .with_changes(&self.settings.hidden_warnings, &draft.hidden_warnings);
            }
            match s.save_to(&self.dirs) {
                Ok(()) => {
                    let before = disk.as_ref().unwrap_or(&s);
                    let _ = kiln_core::savings::observe_change(&self.dirs, before, &s);
                    cx.emit(SettingsEvent::Saved(Box::new(s)));
                    // The Save of the close question also closes.
                    if self.saving.asking {
                        cx.emit(SettingsEvent::Cancelled);
                    }
                }
                Err(e) => self.saving.banner = Some(format!("Could not save settings: {e}")),
            }
        } else {
            self.saving.asking = false;
            self.reveal = self.first_error().map(|(row, _)| row.key);
        }
        cx.notify();
    }

    /// The first row in the order of the page that has an error, and the error.
    pub(super) fn first_error(&self) -> Option<(&'static Setting, &str)> {
        registry::shown().find_map(|(row, _)| {
            let mut keys: Vec<&String> = self
                .errors
                .keys()
                .filter(|k| row_of(k) == row.key)
                .collect();
            keys.sort();
            keys.first().map(|k| (row, self.errors[*k].as_str()))
        })
    }

    pub(super) fn err(&self, key: &str) -> Option<&str> {
        self.errors.get(key).map(String::as_str)
    }

    /// What the footer says went wrong: the first error with the name of its setting.
    pub fn footer_error(&self) -> Option<String> {
        self.first_error()
            .map(|(row, message)| format!("{}: {message}", row.name))
            .or_else(|| self.saving.banner.clone())
    }

    /// Whether the row shows something else than when the page opened.
    pub(super) fn is_unsaved(&self, row: &Setting, control: &Control, cx: &App) -> bool {
        let mut s = self.baseline.clone();
        let mut errors = Errors::new();
        (control.store)(self, &mut s, &mut errors, cx);
        s != self.baseline || self.saving.baseline_errors.get(row.key) != Some(&errors)
    }

    pub(crate) fn unsaved(&self, cx: &App) -> usize {
        registry::shown()
            .filter(|(row, control)| self.is_unsaved(row, control, cx))
            .count()
    }

    /// Whether the row shows something else than the default.
    pub(super) fn differs_from_default(&self, control: &Control, cx: &App) -> bool {
        let default = Settings::default();
        let mut s = default.clone();
        let mut errors = Errors::new();
        (control.store)(self, &mut s, &mut errors, cx);
        s != default || !errors.is_empty()
    }

    pub fn reset(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(reset) = registry::shown()
            .find(|(row, _)| row.key == key)
            .and_then(|(_, control)| control.reset)
        else {
            return;
        };
        self.keep_row_focus(key, window, cx);
        self.errors.retain(|k, _| row_of(k) != key);
        reset(self, &Settings::default(), window, cx);
        cx.notify();
    }

    /// Saves unless a folder is still being looked up in git.
    pub(super) fn request_save(&mut self, cx: &mut Context<Self>) {
        if self.claude.checking_repos == 0 {
            self.save(cx);
        }
    }

    /// Closes the page, asking first in the footer when something is unsaved.
    pub(crate) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unsaved(cx) == 0 {
            cx.emit(SettingsEvent::Cancelled);
        } else {
            self.saving.asking = true;
            window.focus(&self.saving.keep_editing, cx);
            cx.notify();
        }
    }

    /// Closes the page without its edits.
    pub(crate) fn discard(&mut self, cx: &mut Context<Self>) {
        cx.emit(SettingsEvent::Cancelled);
    }

    pub(super) fn stop_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saving.asking = false;
        self.focus_search(window, cx);
        cx.notify();
    }

    /// Esc: takes back the question, else empties the search, else closes.
    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving.asking {
            self.stop_asking(window, cx);
        } else if !self.search.read(cx).value().is_empty() {
            self.clear_search(window, cx);
            self.focus_search(window, cx);
        } else {
            self.request_close(window, cx);
        }
    }

    pub(super) fn key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &ev.keystroke;
        if key.key == "escape" {
            cx.stop_propagation();
            self.escape(window, cx);
        } else if key.key == "s"
            && key.modifiers.secondary(cx)
            && !key.modifiers.shift
            && !key.modifiers.alt
        {
            cx.stop_propagation();
            self.request_save(cx);
        }
    }

    /// Names each value of the settings file that was refused.
    pub fn refused_notice(&self) -> Option<String> {
        let keys = self.settings.unusable_keys();
        (!keys.is_empty()).then(|| {
            format!(
                "Not usable in the settings file, so the default applies: {}",
                keys.join(", ")
            )
        })
    }

    pub(super) fn footer(&self, cx: &mut Context<Self>) -> Div {
        let unsaved = self.unsaved(cx);
        let count = match unsaved {
            0 => String::new(),
            1 => "1 unsaved change".to_string(),
            n => format!("{n} unsaved changes"),
        };
        let error = self.footer_error();
        let status = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .text_size(text::SMALL)
            .child(div().text_color(cx.theme().muted_foreground).child(count))
            .children(error.map(|e| error_text(&e, cx)));
        let save = Button::new("save")
            .primary()
            .h(HIT_TARGET)
            .label("Save")
            .disabled(self.claude.checking_repos > 0)
            .on_click(cx.listener(|this, _, _, cx| this.request_save(cx)));
        let buttons = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(space::SM);
        let buttons = if self.saving.asking {
            let question = buttons
                .child(div().text_size(text::SMALL).child("Save your changes?"))
                .child(save)
                .child(
                    Button::new("keep-editing")
                        .h(HIT_TARGET)
                        .track_focus(&self.saving.keep_editing)
                        .label("Keep editing")
                        .on_click(cx.listener(|this, _, window, cx| this.stop_asking(window, cx))),
                )
                .child(
                    Button::new("discard")
                        .ghost()
                        .h(HIT_TARGET)
                        .ml(space::DESTRUCTIVE)
                        .label("Discard")
                        .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                );
            div().min_w_0().child(wipe_in("settings-ask", question))
        } else {
            buttons.child(save).child(
                Button::new("close")
                    .ghost()
                    .h(HIT_TARGET)
                    .label("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.request_close(window, cx))),
            )
        };
        let footer = div()
            .relative()
            .flex()
            .flex_none()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(space::MD)
            .px(space::XL)
            .py(space::SM)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(status)
            .child(buttons);
        #[cfg(test)]
        let footer = {
            let seen = self.saving.footer.clone();
            footer.child(
                gpui::canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| ())
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
        };
        footer
    }
}

/// Quit, in the General section: macOS has Cmd+Q; elsewhere closing the window no longer quits.
pub(super) fn quit_row() -> Div {
    div()
        .w_full()
        .max_w(px(ROW_WIDTH))
        .flex()
        .flex_none()
        .child(
            Button::new("quit")
                .ghost()
                .h(HIT_TARGET)
                .label("Quit Kiln")
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(QuitKiln), cx);
                }),
        )
}
