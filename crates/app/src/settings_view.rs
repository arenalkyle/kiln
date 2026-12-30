//! Settings screen: sections at the side, a search box on top and a footer that stays on screen.
//! The rows come from the tables in [`registry`].

use std::collections::HashMap;

use gpui::{
    App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Global, IntoElement,
    KeyDownEvent, Render, ScrollHandle, SharedString, Window, div, prelude::*,
};
use gpui_component::Disableable;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Escape, InputState};
use kiln_core::settings::{PanelSides, ThemeChoice};
use kiln_core::{Dirs, Settings};

use crate::tokens::{HIT_TARGET, space};
use crate::ui::{paint_probe, screen};

mod nav;
mod registry;
mod save;
mod sections;
#[cfg(test)]
mod test_access;

#[cfg(test)]
use registry::SECTIONS;
use registry::{Errors, Setting};

pub enum SettingsEvent {
    Saved(Box<Settings>),
    Cancelled,
    /// The accounts were changed and written, without Save.
    AccountsChanged {
        accounts: Vec<kiln_core::settings::Account>,
        folder_accounts: std::collections::BTreeMap<String, String>,
        first_account_name: String,
        first_account_colour: String,
        first_account_removed: bool,
    },
    /// An account was being added, and that is over: added, cancelled or failed.
    AccountStepEnded,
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

/// Under this width of the page the list of sections is a row on top.
const NARROW_BELOW: f32 = 820.0;
/// The width of the list of sections at the side.
const LIST_WIDTH: f32 = 200.0;
/// The widest a row gets.
const ROW_WIDTH: f32 = 640.0;

/// The part of [`Settings`] that shows on the window before Save.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Look {
    pub theme: ThemeChoice,
    pub terminal_font_size: u32,
    pub status_bar_text: u32,
    pub status_bar_hidden: Vec<String>,
    pub panel_sides: PanelSides,
    pub top_hidden: Vec<String>,
}

impl Look {
    pub fn of(s: &Settings) -> Self {
        Self {
            theme: s.theme,
            terminal_font_size: s.terminal_font_size,
            status_bar_text: s.status_bar_text,
            status_bar_hidden: s.status_bar_hidden.clone(),
            panel_sides: s.panel_sides.clone(),
            top_hidden: s.top_bar.hidden.clone(),
        }
    }

    /// Puts the bar items this look shows on `s`, for the bars' menus.
    pub fn show_bars(&self, s: &mut Settings) {
        s.status_bar_hidden.clone_from(&self.status_bar_hidden);
        s.top_bar.hidden.clone_from(&self.top_hidden);
    }
}

struct PrefixRow {
    prefix: Entity<InputState>,
    template: Entity<InputState>,
}

pub struct SettingsView {
    dirs: Dirs,
    settings: Settings,
    /// What the page would save as it opened; unsaved changes are measured against it.
    baseline: Settings,
    saving: save::State,
    general: sections::general::State,
    claude: sections::claude::State,
    tickets: sections::tickets::State,
    terminal: sections::terminal::State,
    reviewer: sections::reviewer::State,
    status_bar: sections::status_bar::State,
    layout: sections::layout::State,
    phone: sections::phone::State,
    notifications: sections::notifications::State,
    errors: Errors,
    keys: sections::shortcuts::Editor,
    search: Entity<InputState>,
    nav: nav::State,
    /// A handle for each row, never a tab stop.
    rows: HashMap<&'static str, FocusHandle>,
    accounts: sections::accounts::Accounts,
    retro: sections::retro::State,
    ghosts: sections::ghosts::State,
    tokens: sections::tokens::State,
    scroll: ScrollHandle,
    /// The row to open and scroll to on the next draw.
    reveal: Option<&'static str>,
    focus: FocusHandle,
    /// The width of the column, or of the window when the page fills it.
    width: f32,
    full: bool,
    had_focus: bool,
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let mut view = Self {
            dirs,
            general: sections::general::State::new(&settings, workspace_prefix, window, cx),
            claude: sections::claude::State::new(&settings, window, cx),
            tickets: sections::tickets::State::new(&settings, window, cx),
            terminal: sections::terminal::State::new(&settings, window, cx),
            reviewer: sections::reviewer::State::new(&settings, window, cx),
            status_bar: sections::status_bar::State::new(&settings, window, cx),
            layout: sections::layout::State::new(&settings, window, cx),
            phone: sections::phone::State::new(&settings, window, cx),
            keys: sections::shortcuts::Editor::new(&settings.shortcuts, cx),
            notifications: sections::notifications::State::new(&settings, window, cx),
            errors: HashMap::new(),
            search,
            nav: nav::State::default(),
            rows: registry::shown()
                .map(|(row, _)| (row.key, cx.focus_handle()))
                .collect(),
            retro: sections::retro::State::new(&settings, window, cx),
            ghosts: sections::ghosts::State::new(&settings, window, cx),
            tokens: sections::tokens::State::new(&settings, window, cx),
            accounts: Default::default(),
            scroll: ScrollHandle::new(),
            reveal: None,
            saving: save::State::new(&settings, window, cx),
            focus: cx.focus_handle(),
            width: 0.0,
            full: false,
            had_focus: true,
            baseline: settings.clone(),
            settings,
        };
        for input in [
            &view.claude.agent,
            &view.tickets.retention,
            &view.reviewer.reviewer_command,
            &view.general.editor_command,
            &view.reviewer.review_timeout,
            &view.notifications.idle_minutes,
            &view.terminal.shell,
            &view.claude.browser_command,
        ] {
            Self::watch(input, cx);
        }
        Self::watch_search(&view.search, cx);
        view.add_prefix_rows(window, cx);
        view.add_pattern_rows(window, cx);
        view.measure_baseline(cx);
        Self::watch_phone(cx);
        view.watch_accounts(window, cx);
        view.watch_retro(cx);
        view.watch_ghost_rules(cx);
        cx.on_focus_lost(window, |this, window, cx| {
            if this.had_focus || this.full {
                this.focus_search(window, cx);
            }
        })
        .detach();
        view.focus_search(window, cx);
        view
    }

    /// `drawn` is false while the column has given way: a page that is not drawn has not had
    /// the keyboard, so it does not take it back later.
    pub(crate) fn set_room(&mut self, width: f32, full: bool, drawn: bool) {
        self.width = width;
        self.full = full;
        self.had_focus &= drawn;
    }

    /// Redraws the page, and with it the count of changes, when `input` changes.
    fn watch(input: &Entity<InputState>, cx: &mut Context<Self>) {
        cx.observe(input, |_, _, cx| cx.notify()).detach();
    }
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.open_revealed(window, cx);
        self.had_focus = self.focus.contains_focused(window, cx);
        let narrow = self.width < NARROW_BELOW;
        let header = self.header(cx);
        let body = self.body(narrow, cx);

        screen(cx)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
            .on_key_down(
                cx.listener(|this, ev: &KeyDownEvent, window, cx| this.key_down(ev, window, cx)),
            )
            .child(header)
            .child(body)
            .child(self.footer(cx))
            .child(paint_probe("settings"))
    }
}
