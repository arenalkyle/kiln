use gpui::{Context, Div, Entity, Window, div, prelude::*};
use kiln_core::recent_folders::FolderChange;
use kiln_core::settings::{PanelSides, ThemeChoice};
use kiln_core::{Dirs, Settings, Workspace};

use super::AppView;
use crate::background;
use crate::bar_menu::{self, MenuEntry};
use crate::panel_sides::Panel;
use crate::settings_view::{Look, SettingsEvent, SettingsView};
use crate::terminal_area::TerminalArea;
use crate::terminal_view::TerminalFontSize;

/// At `let area = area.read(cx);`: What the terminals already run in wins over a file that no
/// longer reads.
pub(super) fn load_start(
    dirs: &Dirs,
    living: &Option<Entity<TerminalArea>>,
    cx: &mut Context<AppView>,
) -> (Settings, Option<Workspace>, Option<String>) {
    let (mut settings, mut notice) = match Settings::load_from(dirs) {
        Ok(s) => (s, None),
        Err(e) => (
            Settings::default(),
            Some(format!("Could not read settings: {e}")),
        ),
    };
    let mut workspace = None;
    if let Some(area) = living {
        let area = area.read(cx);
        workspace = area.workspace().cloned();
        if notice.take().is_some()
            && let Some(kept) = area.settings()
        {
            settings = kept;
        }
    }
    let left = living
        .as_ref()
        .and_then(|area| area.update(cx, |a, _| a.take_look()));
    cx.set_global(TerminalFontSize(settings.terminal_font_size));
    crate::terminal_area::apply_shortcuts(cx, &settings.shortcuts);
    if left.is_some() || settings.theme != ThemeChoice::System {
        crate::tokens::apply_theme(settings.theme, cx);
    }
    if workspace.is_none()
        && let Some(path) = &settings.workspace_path
    {
        match Workspace::open(path) {
            Ok(ws) => workspace = Some(ws),
            Err(e) => {
                notice = Some(format!(
                    "The saved Workspace ({}) could not be opened: {e}",
                    path.display()
                ));
            }
        }
    }
    (settings, workspace, notice)
}

impl AppView {
    pub(super) fn theme_shown(&self) -> ThemeChoice {
        self.preview
            .as_ref()
            .map_or(self.settings.theme, |l| l.theme)
    }

    fn font_shown(&self) -> u32 {
        self.preview
            .as_ref()
            .map_or(self.settings.terminal_font_size, |l| l.terminal_font_size)
    }

    pub(super) fn panel_sides(&self) -> &PanelSides {
        self.preview
            .as_ref()
            .map_or(&self.settings.panel_sides, |l| &l.panel_sides)
    }

    pub(crate) fn top_hidden(&self) -> &[String] {
        self.preview
            .as_ref()
            .map_or(&self.settings.top_bar.hidden, |l| &l.top_hidden)
    }

    /// The saved Settings with the bar items the window shows.
    pub(crate) fn shown_settings(&self) -> Settings {
        let mut s = self.settings.clone();
        if let Some(look) = &self.preview {
            look.show_bars(&mut s);
        }
        s
    }

    /// Shows the unsaved look of the open page on the window. Nothing is written.
    fn show_preview(&mut self, preview: Option<Look>, cx: &mut Context<Self>) {
        if preview == self.preview {
            return;
        }
        let theme = self.theme_shown();
        self.preview = preview;
        if theme != self.theme_shown() {
            crate::tokens::apply_theme(self.theme_shown(), cx);
        }
        cx.set_global(TerminalFontSize(self.font_shown()));
        if let Some(area) = &self.terminals {
            let look = self.preview.clone();
            area.update(cx, |a, cx| a.set_look(look, cx));
        }
        cx.refresh_windows();
        cx.notify();
    }

    pub(super) fn area_status_text(
        &mut self,
        size: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_settings(|s| s.status_bar_text = size, window, cx);
        if self.settings.status_bar_text == size
            && let Some(page) = &self.settings_view
        {
            page.update(cx, |p, cx| p.take_status_text(size, cx));
        }
    }

    pub(super) fn settings_body(&self) -> Div {
        let mut d = div().size_full();
        if let Some(v) = &self.settings_view {
            d = d.child(v.clone());
        }
        d
    }

    pub(super) fn sync_bar_menu(&self, cx: &mut Context<Self>) {
        if self.bar_menu.read(cx).is_open() {
            let settings = self.shown_settings();
            self.bar_menu.update(cx, |menu, _| menu.sync(settings));
        }
    }

    /// At `self._subs.truncate(1);`: Keep only the first subscription (first-run); replace any
    /// settings one.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        if let Some(page) = &self.settings_view {
            page.update(cx, |p, cx| p.take_keyboard(window, cx));
            self.bump(Panel::Settings, cx);
            return;
        }
        let (dirs, settings, prefix) = (
            self.dirs.clone(),
            self.settings.clone(),
            ws.prefix().to_string(),
        );
        let view = cx.new(|cx| SettingsView::new(dirs, settings, prefix, window, cx));
        if let Some(area) = &self.terminals {
            view.update(cx, |v, cx| v.watch_sessions(area, cx));
        }
        let sub = cx.subscribe_in(
            &view,
            window,
            |this, _, ev: &SettingsEvent, window, cx| match ev {
                SettingsEvent::Saved(s) => this.settings_saved((**s).clone(), window, cx),
                SettingsEvent::Cancelled => {
                    this.close_settings(cx);
                    this.focus_terminal(window, cx);
                }
                SettingsEvent::AccountsChanged {
                    accounts,
                    folder_accounts,
                    first_account_name,
                    first_account_colour,
                    first_account_removed,
                } => {
                    this.settings
                        .first_account_name
                        .clone_from(first_account_name);
                    this.settings
                        .first_account_colour
                        .clone_from(first_account_colour);
                    this.settings.first_account_removed = *first_account_removed;
                    this.accounts_changed(accounts.clone(), folder_accounts.clone(), cx);
                }
                SettingsEvent::AccountStepEnded => {
                    this.account_step_ended(cx);
                    if this.settings_view.is_none() {
                        this.focus_terminal(window, cx);
                    }
                }
            },
        );
        let look = cx.observe(&view, |this, page, cx| {
            let look = Look::of(&page.read(cx).previewed(&this.settings, cx));
            let changed = look != Look::of(&this.settings);
            this.show_preview(changed.then_some(look), cx);
        });
        self._subs.truncate(1);
        self._subs.extend([sub, look]);
        self.bump(Panel::Settings, cx);
        if !self.no_room_for_settings() {
            self.reshare(Panel::Settings, true);
            self.save_widths(cx);
        }
        self.settings_view = Some(view);
        cx.notify();
    }

    /// The title bar's button: it closes a column that shows, asking first over unsaved edits.
    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings_view.clone() {
            Some(page) if self.shown(Panel::Settings) => {
                page.update(cx, |p, cx| p.request_close(window, cx));
            }
            _ => self.open_settings(window, cx),
        }
    }

    pub(super) fn first_account_back(&mut self, why: &str, cx: &mut Context<Self>) {
        self.settings.first_account_removed = false;
        if let Some(page) = &self.settings_view {
            page.update(cx, |p, cx| p.first_sign_out_failed(why.to_owned(), cx));
        }
    }

    /// Offers to add an account in Settings: a Claude start waits for one.
    pub(super) fn ask_for_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_main(cx);
        cx.defer(|cx| crate::background::show(cx).detach());
        self.open_settings(window, cx);
        if let Some(page) = &self.settings_view {
            page.update(cx, |p, cx| p.ask_for_account(window, cx));
        }
    }

    /// What waited for the account starts; Settings closes unless it holds unsaved edits.
    fn account_step_ended(&mut self, cx: &mut Context<Self>) {
        let Some(area) = &self.terminals else { return };
        let started = area.update(cx, |a, cx| a.account_step_ended(cx));
        let page = self.settings_view.as_ref();
        if started && page.is_some_and(|p| p.read(cx).unsaved(cx) == 0) {
            self.close_settings(cx);
        }
    }

    /// At `if self.workspace.as_ref().map(Workspace::root) …`: Re-open the Workspace when the path
    /// changed; fall back to the old one on failure.
    ///
    /// At `let muted = self.settings.muted;`: The page's copy may be from before the bell was
    /// pressed.
    ///
    /// At `cx.set_global(TerminalFontSize(self.font_shown()));`: Every open terminal measures its
    /// cells again on its next paint; scrollback stays.
    pub(super) fn settings_saved(
        &mut self,
        saved: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_settings(saved, window, cx);
        if let Some(page) = &self.settings_view {
            page.update(cx, |p, cx| p.take_saved(&self.settings, window, cx));
        }
    }

    fn apply_settings(&mut self, saved: Settings, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().map(Workspace::root) != saved.workspace_path.as_deref()
            && let Some(path) = &saved.workspace_path
            && let Ok(ws) = Workspace::open(path)
        {
            self.workspace = Some(ws);
        }
        let muted = self.settings.muted;
        let stale = saved.muted != muted;
        let theme = self.theme_shown();
        self.settings = Settings { muted, ..saved };
        if theme != self.theme_shown() {
            crate::tokens::apply_theme(self.theme_shown(), cx);
        }
        crate::phone::sync(&self.dirs, &mut self.settings, cx);
        if stale {
            self.save_muted(cx);
        }
        cx.set_global(TerminalFontSize(self.font_shown()));
        crate::terminal_area::apply_shortcuts(cx, &self.settings.shortcuts);
        cx.refresh_windows();
        self.ensure_sidebar(window, cx);
        if let Some(s) = &self.sidebar {
            let days = self.settings.done_retention_days;
            s.update(cx, |s, cx| {
                s.set_retention_days(days, cx);
                s.refresh_ghost(cx);
            });
        }
        if let (Some(area), Some(ws)) = (&self.terminals, &self.workspace) {
            let (root, ws, settings) = (ws.root().to_path_buf(), ws.clone(), self.settings.clone());
            area.update(cx, |a, _| {
                a.set_cwd(root);
                a.set_context(ws, settings);
            });
            area.update(cx, |a, acx| a.clear_hidden(acx));
        }
    }

    /// Takes up accounts the Settings page has written.
    fn accounts_changed(
        &mut self,
        accounts: Vec<kiln_core::settings::Account>,
        folder_accounts: std::collections::BTreeMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        self.settings.accounts = accounts;
        self.settings.folder_accounts = folder_accounts;
        if let (Some(area), Some(ws)) = (&self.terminals, &self.workspace) {
            let (ws, settings) = (ws.clone(), self.settings.clone());
            area.update(cx, |a, _| a.set_context(ws, settings));
        }
    }

    pub(crate) fn choose_bar_entry(
        &mut self,
        entry: MenuEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let MenuEntry::Open { row, .. } = entry {
            cx.defer(|cx| background::show(cx).detach());
            self.open_settings(window, cx);
            if let Some(page) = &self.settings_view {
                page.update(cx, |p, cx| p.open_section_of(row, window, cx));
            }
            return;
        }
        if self.change_settings(|s| bar_menu::apply(&entry, s), window, cx)
            && let Some(page) = &self.settings_view
        {
            page.update(cx, |p, cx| p.take_bar_choice(&entry, &self.settings, cx));
        }
        if let Some(area) = &self.terminals {
            area.update(cx, |_, cx| cx.notify());
        }
    }

    pub(crate) fn change_settings(
        &mut self,
        f: impl FnOnce(&mut Settings),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let saved = Settings::load_from(&self.dirs).and_then(|mut settings| {
            f(&mut settings);
            settings.save_to(&self.dirs)?;
            Ok(settings)
        });
        match saved {
            Ok(settings) => {
                let _ = kiln_core::savings::observe(&self.dirs, &settings);
                self.apply_settings(settings, window, cx);
                if let Some(page) = &self.settings_view {
                    page.update(cx, |p, cx| p.take_current(&self.settings, window, cx));
                }
                true
            }
            Err(e) => {
                if let Some(area) = &self.terminals {
                    let message = format!("Could not save settings: {e}");
                    area.update(cx, |a, cx| a.set_error(message, cx));
                }
                false
            }
        }
    }

    /// The settings the app goes by.
    #[cfg(test)]
    pub fn settings_for_test(&self) -> &Settings {
        &self.settings
    }

    /// Whether the title bar's bell has Kiln muted.
    #[cfg(test)]
    pub fn muted(&self) -> bool {
        self.settings.muted
    }

    /// Mutes or unmutes sounds and desktop notifications, kept over a restart.
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.settings.muted = !self.settings.muted;
        if let (Some(area), Some(ws)) = (&self.terminals, &self.workspace) {
            let (ws, settings) = (ws.clone(), self.settings.clone());
            area.update(cx, |a, _| a.set_context(ws, settings));
        }
        self.save_muted(cx);
        cx.notify();
    }

    /// Writes a change of the start box into the settings file as it is by then, like
    /// [`Self::save_muted`].
    pub(super) fn save_folders(&mut self, change: FolderChange, cx: &mut Context<Self>) {
        change.apply(&mut self.settings);
        let Some(turn) = self.writes.begin("folders", &format!("{change:?}")) else {
            return;
        };
        let id = turn.id;
        let dirs = self.dirs.clone();
        let job = cx.background_spawn(turn.run(move || {
            let mut settings = Settings::load_from(&dirs)?;
            change.apply(&mut settings);
            settings.save_to(&dirs)
        }));
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            let _ = this.update(cx, |this, cx| {
                this.writes.finish(id);
                if let (Err(e), Some(area)) = (saved, &this.terminals) {
                    let message = format!("Could not save the folder: {e}");
                    area.update(cx, |a, cx| a.set_error(message, cx));
                }
            });
        })
        .detach();
    }

    /// Writes `muted` alone into the settings file as it is by then, so that nothing saved by
    /// the Settings page or the CLI is lost.
    fn save_muted(&mut self, cx: &mut Context<Self>) {
        let muted = self.settings.muted;
        let op = if muted { "mute" } else { "unmute" };
        let Some(turn) = self.writes.begin("muted", op) else {
            return;
        };
        let id = turn.id;
        let dirs = self.dirs.clone();
        let job = cx.background_spawn(turn.run(move || {
            let mut settings = Settings::load_from(&dirs)?;
            settings.muted = muted;
            settings.save_to(&dirs)
        }));
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            let _ = this.update(cx, |this, cx| {
                this.writes.finish(id);
                if let (Err(e), Some(area)) = (saved, &this.terminals) {
                    let message = format!("Could not save the mute setting: {e}");
                    area.update(cx, |a, cx| a.set_error(message, cx));
                }
            });
        })
        .detach();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        // Leaving the page gives up on a start that waited for an account.
        if let Some(area) = &self.terminals {
            area.update(cx, |a, cx| a.drop_held_start(cx));
        }
        if self.shown(Panel::Settings) {
            self.reshare(Panel::Settings, false);
            self.save_widths(cx);
        }
        self.settings_view = None;
        self.show_preview(None, cx);
        self.panels.settings_unsaved = false;
        self._subs.truncate(1);
        cx.notify();
    }
}
