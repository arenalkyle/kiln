//! Settings screen: sections at the side, a search box on top and a footer that stays on screen.
//! The rows come from the tables in [`registry`].

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Global, IntoElement, KeyDownEvent, Render, ScrollHandle, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use gpui_base::ScrollBounce;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Escape, Input, InputState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Disableable, Selectable};
use kiln_core::kit::AgentUse;
use kiln_core::settings::PanelSides;
use kiln_core::settings::ThemeChoice;
use kiln_core::validate::validate_settings;
use kiln_core::{Dirs, ReviewerCli, Settings};

use crate::background::QuitKiln;
use crate::bar_menu::{BarItem, MenuEntry, Toggle};
use crate::motion::wipe_in;
use crate::tokens::{HIT_TARGET, space, text};
use crate::top_bar::{TopItem, name_of};
use crate::ui::{error_text, paint_probe, screen};

mod preview;
mod registry;
mod sections;

use preview::{PANEL_FROM, Previews};
use registry::{Control, Errors, SECTIONS, Section, Setting, row_of};
use sections::REPOS;

pub enum SettingsEvent {
    Saved(Box<Settings>),
    Cancelled,
    /// The accounts were changed and written, without Save.
    AccountsChanged {
        accounts: Vec<kiln_core::settings::Account>,
        folder_accounts: std::collections::BTreeMap<String, String>,
        first_account_name: String,
    },
}

impl EventEmitter<SettingsEvent> for SettingsView {}

#[cfg(test)]
pub(crate) fn has_row(key: &str) -> bool {
    registry::shown().any(|(row, _)| row.key == key)
}

/// How many buttons the section list has.
#[cfg(test)]
pub(crate) fn listed_sections() -> usize {
    SECTIONS
        .iter()
        .filter(|s| s.shown().next().is_some())
        .count()
}

/// The section last shown, kept while Kiln runs.
#[derive(Clone, Copy, Default)]
struct ChosenSection(usize);

impl Global for ChosenSection {}

/// Under this window width the list of sections is a row on top.
const NARROW_BELOW: f32 = 820.0;
/// The width of the list of sections at the side.
const LIST_WIDTH: f32 = 200.0;
/// The widest a row gets.
const ROW_WIDTH: f32 = 640.0;

struct PrefixRow {
    prefix: Entity<InputState>,
    template: Entity<InputState>,
}

pub struct SettingsView {
    dirs: Dirs,
    settings: Settings,
    /// What the page would save as it opened; unsaved changes are measured against it.
    baseline: Settings,
    baseline_errors: HashMap<&'static str, Errors>,
    workspace_path: Option<PathBuf>,
    /// Prefix of the open Workspace (read-only here).
    workspace_prefix: String,
    agent: Entity<InputState>,
    retention: Entity<InputState>,
    /// Terminal text size, changed with the minus and plus buttons.
    font_size: u32,
    reviewer_command: Entity<InputState>,
    editor_command: Entity<InputState>,
    review_timeout: Entity<InputState>,
    reviewer: ReviewerCli,
    theme: ThemeChoice,
    shell: Entity<InputState>,
    /// The shells on this PC, looked up once.
    shells: Vec<&'static str>,
    /// The status bar items switched off, in the order of the page.
    status_hidden: Vec<String>,
    status_text: u32,
    top_order: Vec<TopItem>,
    top_hidden: Vec<String>,
    top_reset: bool,
    browser_command: Entity<InputState>,
    result_cards: bool,
    tickets_enabled: bool,
    notifications: bool,
    notify_when_finished: bool,
    claude_scrollback: bool,
    keep_awake: bool,
    phone_on: bool,
    phone_keep_awake: bool,
    /// The kinds of notification switched off.
    phone_notify_off: Vec<String>,
    idle_minutes: Entity<InputState>,
    sounds: bool,
    sound_permission: bool,
    sound_idle: bool,
    sound_finished: bool,
    rows: Vec<PrefixRow>,
    no_comment_repos: Vec<PathBuf>,
    /// Folders still being looked up in git; saving waits for them.
    checking_repos: usize,
    errors: Errors,
    banner: Option<String>,
    keys: sections::shortcuts::Editor,
    panel_sides: PanelSides,
    search: Entity<InputState>,
    /// The search text at the last change, to scroll back to the top when it changes.
    query: SharedString,
    preview: Previews,
    accounts: sections::accounts::Accounts,
    agents_in_use: Option<(PathBuf, Vec<AgentUse>)>,
    retro: sections::retro::State,
    ghosts: sections::ghosts::State,
    tokens: sections::tokens::State,
    scroll: ScrollHandle,
    /// The row to open and scroll to on the next draw.
    reveal: Option<&'static str>,
    /// Whether the footer is asking about unsaved changes.
    asking: bool,
    keep_editing: FocusHandle,
    focus: FocusHandle,
    #[cfg(test)]
    footer: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
}

fn take_name(list: &mut Vec<String>, saved: &[String], name: &str) {
    list.retain(|h| h != name);
    if saved.iter().any(|h| h == name) {
        list.push(name.to_owned());
    }
}

/// A check box that carries the name of its setting.
fn switch(
    row: &Setting,
    checked: bool,
    enabled: bool,
    cx: &mut Context<SettingsView>,
    set: impl Fn(&mut SettingsView, bool, &mut Context<SettingsView>) + 'static,
) -> Div {
    div().child(
        Checkbox::new(SharedString::from(format!("setting-{}", row.key)))
            .min_h(HIT_TARGET)
            .py(space::XS)
            .label(row.name)
            .checked(checked)
            .disabled(!enabled)
            .on_click(cx.listener(move |this, on: &bool, _, cx| set(this, *on, cx))),
    )
}

impl SettingsView {
    pub fn new(
        dirs: Dirs,
        settings: Settings,
        workspace_prefix: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let agent_value = settings.agent_command.clone();
        let days = settings.done_retention_days.to_string();
        let reviewer_command_value = settings.reviewer_command.clone().unwrap_or_default();
        let timeout_value = settings.review_timeout_secs.to_string();
        let editor_value = settings.editor_command.clone();
        let idle_value = settings.idle_alert_minutes.to_string();
        let shell_value = settings.shell.clone();
        let browser_value = settings.playwright_mcp_command.clone();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let mut view = Self {
            dirs,
            workspace_path: settings.workspace_path.clone(),
            workspace_prefix,
            agent: cx.new(|cx| InputState::new(window, cx).default_value(agent_value)),
            retention: cx.new(|cx| InputState::new(window, cx).default_value(days)),
            reviewer_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(reviewer_command_value)
                    .placeholder("Default: the built-in command of the chosen reviewer")
            }),
            editor_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(editor_value)
                    .placeholder("Default: the system's application for the file")
            }),
            review_timeout: cx.new(|cx| InputState::new(window, cx).default_value(timeout_value)),
            font_size: settings.terminal_font_size,
            reviewer: settings.reviewer_cli,
            theme: settings.theme,
            shell: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(shell_value)
                    .placeholder("Default: the system's shell")
            }),
            shells: crate::terminal_area::found_shells(),
            status_hidden: sections::status_bar::in_order(settings.status_bar_hidden.clone()),
            status_text: settings.status_bar_text,
            top_order: crate::top_bar::ordered(&settings.top_bar.order),
            top_hidden: sections::layout::in_top_order(settings.top_bar.hidden.clone()),
            top_reset: false,
            browser_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(browser_value)
                    .placeholder("Off")
            }),
            result_cards: settings.result_cards,
            tickets_enabled: settings.tickets_enabled,
            notifications: settings.notifications,
            notify_when_finished: settings.notify_when_finished,
            claude_scrollback: settings.claude_scrollback,
            keep_awake: settings.keep_awake,
            phone_on: settings.phone.on,
            phone_keep_awake: settings.phone.keep_awake,
            phone_notify_off: settings.phone.notify_off.clone(),
            panel_sides: settings.panel_sides.clone(),
            keys: sections::shortcuts::Editor::new(&settings.shortcuts, cx),
            idle_minutes: cx.new(|cx| InputState::new(window, cx).default_value(idle_value)),
            sounds: settings.sounds,
            sound_permission: settings.sound_permission,
            sound_idle: settings.sound_idle,
            sound_finished: settings.sound_finished,
            rows: Vec::new(),
            no_comment_repos: settings.no_comment_repos.clone(),
            checking_repos: 0,
            errors: HashMap::new(),
            banner: None,
            search,
            query: SharedString::default(),
            preview: Previews::new(cx),
            retro: sections::retro::State::new(&settings, window, cx),
            ghosts: sections::ghosts::State::new(&settings, window, cx),
            tokens: sections::tokens::State::new(&settings, window, cx),
            accounts: Default::default(),
            agents_in_use: None,
            scroll: ScrollHandle::new(),
            reveal: None,
            asking: false,
            keep_editing: cx.focus_handle(),
            focus: cx.focus_handle(),
            #[cfg(test)]
            footer: Default::default(),
            baseline: settings.clone(),
            baseline_errors: HashMap::new(),
            settings,
        };
        for input in [
            &view.agent,
            &view.retention,
            &view.reviewer_command,
            &view.editor_command,
            &view.review_timeout,
            &view.idle_minutes,
            &view.shell,
            &view.browser_command,
        ] {
            Self::watch(input, cx);
        }
        cx.observe(&view.search, |this, search, cx| {
            let query = search.read(cx).value();
            if query != this.query {
                this.query = query;
                this.scroll.set_offset(Default::default());
            }
            cx.notify();
        })
        .detach();
        for p in view.settings.external_prefixes.clone() {
            view.add_row(&p.prefix, &p.url_template, window, cx);
        }
        let mut baseline = view.settings.clone();
        for (row, control) in registry::shown() {
            let mut errors = Errors::new();
            (control.store)(&view, &mut baseline, &mut errors, cx);
            view.baseline_errors.insert(row.key, errors);
        }
        view.baseline = baseline;
        view.watch_rows(window, cx);
        Self::watch_phone(cx);
        view.watch_accounts(window, cx);
        view.watch_retro(cx);
        view.watch_ghost_rules(cx);
        cx.on_focus_lost(window, |this, window, cx| this.focus_search(window, cx))
            .detach();
        view.focus_search(window, cx);
        view
    }

    /// Redraws the page, and with it the count of changes, when `input` changes.
    fn watch(input: &Entity<InputState>, cx: &mut Context<Self>) {
        cx.observe(input, |_, _, cx| cx.notify()).detach();
    }

    fn focus_search(&self, window: &mut Window, cx: &mut App) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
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
                        &mut self.top_hidden,
                        &mut self.settings.top_bar.hidden,
                        &mut self.baseline.top_bar.hidden,
                    ] {
                        take_name(list, &saved.top_bar.hidden, name_of(item));
                        *list = sections::layout::in_top_order(std::mem::take(list));
                    }
                }
                BarItem::Status(name) => {
                    for list in [
                        &mut self.status_hidden,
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
                    self.notifications = saved.notifications;
                    self.settings.notifications = saved.notifications;
                    self.baseline.notifications = saved.notifications;
                }
                Toggle::Sounds => {
                    self.sounds = saved.sounds;
                    self.settings.sounds = saved.sounds;
                    self.baseline.sounds = saved.sounds;
                }
                Toggle::ResultCards => {
                    self.result_cards = saved.result_cards;
                    self.settings.result_cards = saved.result_cards;
                    self.baseline.result_cards = saved.result_cards;
                }
            },
            MenuEntry::Open { .. } | MenuEntry::Separator => {}
        }
        cx.notify();
    }

    /// Validate and save atomically; emits `Saved` on success, shows inline errors otherwise.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.errors.clear();
        self.banner = None;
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
                "id_prefix" => self.banner = Some(e.to_string()),
                _ => {}
            }
        }
        if let Some(why) = crate::terminal_area::missing_shell(&s.shell) {
            errors.entry("shell".into()).or_insert(why);
        }
        self.errors = errors;

        if self.errors.is_empty() && self.banner.is_none() {
            // The start box writes these while the page is open; what the page itself changes
            // in them is on disk already.
            let disk = Settings::load_from(&self.dirs).ok();
            if let Some(disk) = &disk {
                s.pinned_folders.clone_from(&disk.pinned_folders);
                s.folder_accounts.clone_from(&disk.folder_accounts);
                s.first_account_name.clone_from(&disk.first_account_name);
            }
            match s.save_to(&self.dirs) {
                Ok(()) => {
                    let before = disk.as_ref().unwrap_or(&s);
                    let _ = kiln_core::savings::observe_change(&self.dirs, before, &s);
                    cx.emit(SettingsEvent::Saved(Box::new(s)));
                }
                Err(e) => self.banner = Some(format!("Could not save settings: {e}")),
            }
        } else {
            self.asking = false;
            self.reveal = self.first_error().map(|(row, _)| row.key);
        }
        cx.notify();
    }

    /// The first row in the order of the page that has an error, and the error.
    fn first_error(&self) -> Option<(&'static Setting, &str)> {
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

    fn err(&self, key: &str) -> Option<&str> {
        self.errors.get(key).map(String::as_str)
    }

    /// What the footer says went wrong: the first error with the name of its setting.
    pub fn footer_error(&self) -> Option<String> {
        self.first_error()
            .map(|(row, message)| format!("{}: {message}", row.name))
            .or_else(|| self.banner.clone())
    }

    /// Whether the row shows something else than when the page opened.
    fn is_unsaved(&self, row: &Setting, control: &Control, cx: &App) -> bool {
        let mut s = self.baseline.clone();
        let mut errors = Errors::new();
        (control.store)(self, &mut s, &mut errors, cx);
        s != self.baseline || self.baseline_errors.get(row.key) != Some(&errors)
    }

    fn unsaved(&self, cx: &App) -> usize {
        registry::shown()
            .filter(|(row, control)| self.is_unsaved(row, control, cx))
            .count()
    }

    /// Whether the row shows something else than the default.
    fn differs_from_default(&self, control: &Control, cx: &App) -> bool {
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
    fn request_save(&mut self, cx: &mut Context<Self>) {
        if self.checking_repos == 0 {
            self.save(cx);
        }
    }

    /// Closes the page, asking first in the footer when something is unsaved.
    fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unsaved(cx) == 0 {
            cx.emit(SettingsEvent::Cancelled);
        } else {
            self.asking = true;
            window.focus(&self.keep_editing, cx);
            cx.notify();
        }
    }

    fn stop_asking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = false;
        self.focus_search(window, cx);
        cx.notify();
    }

    /// Esc: takes back the question, else empties the search, else closes.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking {
            self.stop_asking(window, cx);
        } else if !self.search.read(cx).value().is_empty() {
            self.clear_search(window, cx);
            self.focus_search(window, cx);
        } else {
            self.request_close(window, cx);
        }
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn choose(&mut self, section: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.set_global(ChosenSection(section));
        self.scroll = ScrollHandle::new();
        self.query = SharedString::default();
        self.clear_search(window, cx);
    }

    /// The sections on screen, each with its rows: the chosen one, or what the search finds.
    fn listed(
        &self,
        cx: &App,
    ) -> Vec<(&'static Section, Vec<(&'static Setting, &'static Control)>)> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let chosen = cx
            .try_global::<ChosenSection>()
            .copied()
            .unwrap_or_default();
        SECTIONS
            .iter()
            .enumerate()
            .filter(|(i, _)| !query.is_empty() || *i == chosen.0)
            .map(|(_, section)| {
                let rows = section
                    .shown()
                    .filter(|(row, _)| row.matches(&query))
                    .collect::<Vec<_>>();
                (*section, rows)
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect()
    }

    /// Opens the section of the row and scrolls to it.
    fn show_row(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(section) = SECTIONS
            .iter()
            .position(|s| s.shown().any(|(row, _)| row.key == key))
        else {
            return;
        };
        self.choose(section, window, cx);
        if let Some(i) = SECTIONS[section]
            .shown()
            .position(|(row, _)| row.key == key)
        {
            self.scroll.scroll_to_item(i + 1);
        }
    }

    /// Opens the section of the row, as a click in the list of sections does.
    pub fn open_section_of(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_row(key, window, cx);
        cx.notify();
    }

    fn setting_row(
        &self,
        row: &'static Setting,
        control: &'static Control,
        inline: Option<&Settings>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = cx.theme().muted_foreground;
        let mut col = div()
            .id(SharedString::from(format!("row-{}", row.key)))
            .track_focus(&self.preview.rows[row.key])
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.preview.hovered = Some(row.key);
                    cx.notify();
                }
            }))
            .w_full()
            .max_w(px(ROW_WIDTH))
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::XS);
        if !control.labelled {
            col = col.child(div().text_size(text::BODY).child(row.name));
        }
        col = col
            .child((control.draw)(self, row, cx))
            .child(
                div()
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child(row.description),
            )
            .children(self.err(row.key).map(|e| error_text(e, cx)));
        if control.reset.is_some() && self.differs_from_default(control, cx) {
            col = col.child(
                div().flex().child(
                    Button::new(SharedString::from(format!("reset-{}", row.key)))
                        .ghost()
                        .h(HIT_TARGET)
                        .label("Reset to default")
                        .accessibility_label(format!("Reset {} to default", row.name))
                        .tooltip(format!("Default: {}", row.default))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reset(row.key, window, cx);
                        })),
                ),
            );
        }
        if let Some(draft) = inline.filter(|_| self.preview.focused == Some(row.key)) {
            col = col.child(wipe_in(
                "settings-preview-under",
                self.preview_of(row, draft, cx),
            ));
        }
        col
    }

    /// The rows on screen under a heading for each section, as direct children of the scrolled
    /// area so that it can scroll to one of them.
    fn content(&self, inline: Option<&Settings>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let searching = !self.search.read(cx).value().trim().is_empty();
        for (section, rows) in self.listed(cx) {
            out.push(
                div()
                    .w_full()
                    .max_w(px(ROW_WIDTH))
                    .flex_none()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(section.title)
                    .into_any_element(),
            );
            for (row, control) in rows {
                out.push(
                    self.setting_row(row, control, inline, cx)
                        .into_any_element(),
                );
            }
            if !searching && std::ptr::eq(section, SECTIONS[0]) && !cfg!(target_os = "macos") {
                out.push(quit_row().into_any_element());
            }
        }
        if out.is_empty() {
            out.push(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child("No setting matches.")
                    .into_any_element(),
            );
        }
        out
    }

    fn section_list(&self, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let chosen = cx
            .try_global::<ChosenSection>()
            .copied()
            .unwrap_or_default();
        let searching = !self.search.read(cx).value().trim().is_empty();
        let list = div()
            .id("settings-sections")
            .flex()
            .flex_none()
            .gap(space::XS);
        let list = if narrow {
            list.flex_row().flex_wrap().px(space::XL).pb(space::SM)
        } else {
            list.flex_col()
                .w(px(LIST_WIDTH))
                .min_h_0()
                .p(space::MD)
                .overflow_y_scroll()
        };
        SECTIONS
            .iter()
            .enumerate()
            .filter(|(_, s)| s.shown().next().is_some())
            .fold(list, |list, (i, section)| {
                list.child(
                    Button::new(SharedString::from(format!("section-{i}")))
                        .ghost()
                        .h(HIT_TARGET)
                        .label(section.title)
                        .selected(!searching && i == chosen.0)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(i, window, cx)),
                        ),
                )
            })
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

    fn footer(&self, cx: &mut Context<Self>) -> Div {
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
            .disabled(self.checking_repos > 0)
            .on_click(cx.listener(|this, _, _, cx| this.request_save(cx)));
        let buttons = div().flex().flex_none().items_center().gap(space::SM);
        let buttons = if self.asking {
            let question = buttons
                .child(div().text_size(text::SMALL).child("Save your changes?"))
                .child(save)
                .child(
                    Button::new("keep-editing")
                        .h(HIT_TARGET)
                        .track_focus(&self.keep_editing)
                        .label("Keep editing")
                        .on_click(cx.listener(|this, _, window, cx| this.stop_asking(window, cx))),
                )
                .child(
                    Button::new("discard")
                        .ghost()
                        .h(HIT_TARGET)
                        .ml(space::DESTRUCTIVE)
                        .label("Discard")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Cancelled))),
                );
            div().child(wipe_in("settings-ask", question))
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
            let seen = self.footer.clone();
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

#[cfg(test)]
impl SettingsView {
    pub fn listed_keys(&self, cx: &App) -> Vec<&'static str> {
        self.listed(cx)
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .map(|(row, _)| row.key)
            .collect()
    }

    pub fn unsaved_count(&self, cx: &App) -> usize {
        self.unsaved(cx)
    }

    pub fn asking(&self) -> bool {
        self.asking
    }

    pub fn footer_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.footer.get()
    }

    /// The scrolled area of the rows.
    pub fn content_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.scroll.bounds()
    }

    pub fn scrolled_by(&self) -> gpui::Pixels {
        self.scroll.offset().y
    }

    pub fn scroll_to_y(&self, y: gpui::Pixels) {
        self.scroll.set_offset(gpui::point(px(0.0), y));
    }

    pub fn focus_row(&self, key: &str, window: &mut Window, cx: &mut App) {
        window.focus(&self.preview.rows[key], cx);
    }

    pub fn row_has_focus(&self, key: &str, window: &Window, cx: &App) -> bool {
        self.preview.rows[key].contains_focused(window, cx)
    }

    /// Where the row is on screen.
    pub fn row_bounds(&self, key: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
        let i = SECTIONS
            .iter()
            .find_map(|s| s.shown().position(|(row, _)| row.key == key))?;
        self.scroll.bounds_for_item(i + 1)
    }

    /// As the pointer over the row would, for screenshots, which take the focus away.
    pub fn point_at(&mut self, key: &str, cx: &mut Context<Self>) {
        self.preview.hovered = registry::shown()
            .find(|(row, _)| row.key == key)
            .map(|(row, _)| row.key);
        cx.notify();
    }

    pub fn previewed(&self) -> Option<&'static str> {
        self.preview.shown()
    }

    /// Whether the previewed setting draws the Ticket sidebar.
    pub fn preview_has_sidebar(&self, cx: &App) -> bool {
        let draft = self.draft(cx);
        registry::shown()
            .find(|(row, _)| Some(row.key) == self.preview.shown())
            .and_then(|(row, _)| preview::picture(row, &draft))
            .is_some_and(|p| p.sidebar.is_some())
    }

    /// Whether the row of `key`, in the section on screen, is inside the scrolled area.
    pub fn is_in_view(&self, key: &str) -> bool {
        SECTIONS
            .iter()
            .find_map(|s| s.shown().position(|(row, _)| row.key == key))
            .and_then(|i| self.scroll.bounds_for_item(i + 1))
            .is_some_and(|item| {
                let area = self.scroll.bounds();
                let top = item.top() + self.scroll.offset().y;
                top >= area.top() && top < area.bottom()
            })
    }
}

/// Quit, in the General section: macOS has Cmd+Q; elsewhere closing the window no longer quits.
fn quit_row() -> Div {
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

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(key) = self.reveal.take() {
            self.show_row(key, window, cx);
        }
        self.watch_rows(window, cx);
        let width = window.viewport_size().width.as_f32();
        let narrow = width < NARROW_BELOW;
        let beside = width >= PANEL_FROM;
        let draft = self.draft(cx);
        let header = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::SM)
            .px(space::XL)
            .py(space::MD)
            .child(
                div()
                    .text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(
                div()
                    .max_w(px(ROW_WIDTH))
                    .child(Input::new(&self.search).cleanable(true)),
            )
            .children(self.refused_notice().map(|text| error_text(&text, cx)));
        let content = self.content((!beside).then_some(&draft), cx);
        let area = div()
            .id("settings-scroll")
            .size_full()
            .flex()
            .flex_col()
            .gap(space::LG)
            .px(space::XL)
            .py(space::MD)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(content);
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .map(|body| {
                if narrow {
                    body.flex_col()
                } else {
                    body.flex_row()
                }
            })
            .child(self.section_list(narrow, cx))
            .child(
                div()
                    .id("settings-rows")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        if !*over {
                            this.preview.hovered = None;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .child(
                                ScrollBounce::new("settings-bounce", &self.scroll, area)
                                    .enabled(true),
                            )
                            .vertical_scrollbar(&self.scroll),
                    )
                    .children(beside.then(|| self.preview_panel(&draft, cx))),
            );

        screen(cx)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let key = &ev.keystroke;
                if key.key == "escape" {
                    cx.stop_propagation();
                    this.escape(window, cx);
                } else if key.key == "s"
                    && key.modifiers.secondary(cx)
                    && !key.modifiers.shift
                    && !key.modifiers.alt
                {
                    cx.stop_propagation();
                    this.request_save(cx);
                }
            }))
            .child(header)
            .child(body)
            .child(self.footer(cx))
            .child(paint_probe("settings"))
    }
}
