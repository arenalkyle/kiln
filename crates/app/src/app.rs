//! Root view: owns Settings and the open Workspace and switches between screens.

use std::path::PathBuf;

use gpui::{
    ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render, Subscription, Task, Window, actions, div,
    prelude::*, px,
};
use gpui_component::{ActiveTheme, TitleBar};
use kiln_core::ui_state::{
    DiffSidebarState, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, SidebarState, WindowState,
    clamp_sidebar_width,
};
use kiln_core::{Dirs, Settings, Workspace};

use crate::background;
use crate::cards_model::PanelTarget;
use crate::diff_sidebar::{DiffSidebar, ToggleDiffPanel, UNFOLDED_WIDTH};
use crate::first_run::{FirstRunView, Opened};
use crate::motion::{rubber_clamp, settle};
use crate::restore_bar::RestoreBar;
use crate::session_bar::SessionBar;
use crate::settings_view::{SettingsEvent, SettingsView};
use crate::sidebar::{FocusFilter, FocusQuickCreate, FocusTarget, TicketsSidebar, ToggleSidebar};
use crate::terminal_area::{AreaEvent, TerminalArea};
use crate::terminal_view::TerminalFontSize;
use crate::terminal_window::TerminalWindow;
use crate::todo_panel::{self, CloseTodo, TodoPanel};
use crate::tokens::{space, text};
use crate::toolbar::{COMPACT_BELOW, ToolbarButton, separator};
use crate::ui::{paint_probe, screen};
use crate::window_state;
use crate::writes::{QUIT_LIMIT, Writes};
use kiln_core::windows::MAIN_WINDOW;

actions!(kiln, [OpenSettings]);

/// The window is written this long after it last moved or was resized.
const WINDOW_SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(500);
/// Room a divider stretches into past its least or greatest width.
pub(crate) const DIVIDER_STRETCH: f32 = 96.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScreenKind {
    FirstRun,
    Main,
    Settings,
}

pub struct AppView {
    dirs: Dirs,
    settings: Settings,
    workspace: Option<Workspace>,
    screen: ScreenKind,
    first_run: Entity<FirstRunView>,
    settings_view: Option<Entity<SettingsView>>,
    terminals: Option<Entity<TerminalArea>>,
    main_terminals: Option<Entity<TerminalWindow>>,
    session_bar: Option<Entity<SessionBar>>,
    restore_bar: Option<Entity<RestoreBar>>,
    /// Only while Settings has Tickets on.
    sidebar: Option<Entity<TicketsSidebar>>,
    todo_panel: Option<Entity<TodoPanel>>,
    todo_subs: Option<[Subscription; 2]>,
    /// Not remembered: the Todo panel starts closed.
    todo_open: bool,
    /// The Workspace the diff panel, Todo panel and ticket sidebar were made for.
    sidebar_root: Option<PathBuf>,
    sidebar_state: SidebarState,
    sidebar_drag: bool,
    /// How far a divider drag is stretched past a width limit; springs back to 0 on release.
    sidebar_over: f32,
    diff_over: f32,
    diff_panel: Option<Entity<DiffSidebar>>,
    diff_sub: Option<Subscription>,
    diff_state: DiffSidebarState,
    diff_drag: bool,
    panel_sub: Option<Subscription>,
    area_sub: Option<Subscription>,
    /// The main window as last seen, until it is written.
    window_state: Option<WindowState>,
    window_save: Task<()>,
    focus: FocusHandle,
    /// Writes of the settings file from outside the Settings page.
    writes: Writes,
    _quit: Subscription,
    _window_subs: [Subscription; 2],
    _subs: Vec<Subscription>,
    /// Shells are being looked at before the window closes.
    pub(crate) closing_window: bool,
}

impl AppView {
    /// At `let living = background::take_area(cx);`: The terminals that went on without a window,
    /// if Kiln had none (ADR-0016).
    ///
    /// At `let area = area.read(cx);`: What the terminals already run in wins over a file that no
    /// longer reads.
    ///
    /// At `_quit: cx.on_app_quit(|this: &mut Self, _|`: Quitting waits for a write of the settings
    /// still queued.
    pub fn new(dirs: Dirs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        background::register(dirs.clone(), window, cx.weak_entity(), cx);
        let living = background::take_area(cx);
        let (mut settings, mut notice) = match Settings::load_from(&dirs) {
            Ok(s) => (s, None),
            Err(e) => (
                Settings::default(),
                Some(format!("Could not read settings: {e}")),
            ),
        };
        let mut workspace = None;
        if let Some(area) = &living {
            let area = area.read(cx);
            workspace = area.workspace().cloned();
            if notice.take().is_some()
                && let Some(kept) = area.settings()
            {
                settings = kept;
            }
        }
        cx.set_global(TerminalFontSize(settings.terminal_font_size));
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
        let first_run = cx.new(|cx| FirstRunView::new(&settings.id_prefix, notice, window, cx));
        let sub = cx.subscribe_in(&first_run, window, |this, _, ev: &Opened, window, cx| {
            this.workspace_opened(ev.0.clone(), window, cx);
        });
        let screen = if workspace.is_some() {
            ScreenKind::Main
        } else {
            ScreenKind::FirstRun
        };
        let window_subs = [
            cx.observe_window_bounds(window, Self::window_moved),
            cx.on_app_quit(|this: &mut Self, _| {
                this.save_window_state();
                std::future::ready(())
            }),
        ];
        crate::phone::sync(&dirs, &mut settings, cx);
        let sidebar_state = SidebarState::load(&dirs);
        let diff_state = DiffSidebarState::load(&dirs);
        let mut this = Self {
            dirs,
            settings,
            workspace,
            screen,
            first_run,
            settings_view: None,
            terminals: None,
            main_terminals: None,
            session_bar: None,
            restore_bar: None,
            sidebar: None,
            todo_panel: None,
            todo_subs: None,
            todo_open: false,
            sidebar_root: None,
            sidebar_state,
            sidebar_drag: false,
            sidebar_over: 0.0,
            diff_over: 0.0,
            diff_panel: None,
            diff_sub: None,
            diff_state,
            diff_drag: false,
            panel_sub: None,
            area_sub: None,
            window_state: None,
            window_save: Task::ready(()),
            focus: cx.focus_handle(),
            writes: Writes::default(),
            _quit: cx.on_app_quit(|this: &mut Self, _| {
                this.writes.drain(QUIT_LIMIT);
                std::future::ready(())
            }),
            _window_subs: window_subs,
            _subs: vec![sub],
            closing_window: false,
        };
        let reattach = living.is_some();
        if let Some(area) = living {
            this.attach_terminals(area, window, cx);
        }
        this.ensure_terminals(window, cx);
        this.ensure_sidebar(window, cx);
        if reattach && let Some(area) = &this.terminals {
            area.update(cx, |a, acx| a.leave_background(acx));
        }
        this
    }

    /// At `self.window_save = cx.spawn(async move |this, cx|`: Replacing the task cancels the one
    /// waiting.
    fn window_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window_state = Some(window_state::current(window, cx));
        self.window_save = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WINDOW_SAVE_AFTER).await;
            let _ = this.update(cx, |this, _| this.save_window_state());
        });
    }

    /// At `let _ = state.save(&self.dirs);`: A convenience only: a failed write loses the
    /// remembered window.
    fn save_window_state(&mut self) {
        if let Some(state) = self.window_state.take() {
            let _ = state.save(&self.dirs);
        }
    }

    /// Creates the terminal area once a Workspace is open; terminals outlive screen switches.
    fn ensure_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        let (ws, settings) = (ws.clone(), self.settings.clone());
        match &self.terminals {
            Some(area) => area.update(cx, |a, _| {
                a.set_cwd(ws.root().to_path_buf());
                a.set_context(ws, settings);
            }),
            None => {
                let dirs = self.dirs.clone();
                let area = cx.new(|cx| TerminalArea::new(&dirs, ws, settings, window, cx));
                self.attach_terminals(area, window, cx);
            }
        }
    }

    /// Builds the main window's views onto `area`.
    ///
    /// At `self.area_sub = Some(cx.subscribe(&area, |this, …`: A header chip's "Open ticket" shows
    /// the sidebar (the sidebar opens the detail).
    ///
    /// At `cx.defer(|cx| background::show(cx).detach());`: Asked from a detached window, the
    /// question is behind it.
    ///
    /// At `let panel = main.read(cx).cards_panel().clone();`: The Catch up button shows whether its
    /// view is open.
    fn attach_terminals(
        &mut self,
        area: Entity<TerminalArea>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main = {
            let area = area.clone();
            cx.new(|cx| TerminalWindow::new(area, MAIN_WINDOW, window, cx))
        };
        self.area_sub = Some(cx.subscribe(&area, |this, _, ev: &AreaEvent, cx| {
            if matches!(ev, AreaEvent::OpenTicket(_)) && this.settings.tickets_enabled {
                this.set_sidebar_collapsed(false, cx);
            }
            if matches!(ev, AreaEvent::AskingToQuit) {
                this.show_main(cx);
                cx.defer(|cx| background::show(cx).detach());
            }
            if matches!(ev, AreaEvent::ShowDiff) {
                this.set_diff_panel_collapsed(false, cx);
            }
            let panel = this.main_terminals.as_ref();
            let panel = panel.map(|main| main.read(cx).cards_panel().clone());
            match (ev, panel) {
                (AreaEvent::ShowCard(id), Some(panel)) => {
                    panel.update(cx, |p, cx| p.show_card(id.clone(), cx));
                }
                (AreaEvent::ShowSessionCard(session), Some(panel)) => {
                    panel.update(cx, |p, cx| p.show_asked(session.clone(), cx));
                }
                _ => {}
            }
        }));
        let panel = main.read(cx).cards_panel().clone();
        self.panel_sub = Some(cx.observe(&panel, |_, _, cx| cx.notify()));
        self.restore_bar = Some(cx.new(|cx| RestoreBar::new(area.clone(), cx)));
        self.terminals = Some(area);
        self.main_terminals = Some(main);
        let area = self.terminals.clone();
        self.session_bar =
            area.map(|a| cx.new(|cx| SessionBar::new(a, MAIN_WINDOW, panel.clone(), window, cx)));
    }

    /// Creates the diff and Todo panels for the open Workspace (again when the Workspace changed)
    /// and, while Tickets are on, the ticket sidebar; turning Tickets off drops the sidebar.
    ///
    /// At `self.diff_sub = Some(cx.observe(&diff, |_, _, cx| …`: Unfolding a file widens the
    /// sidebar, which the layout here decides.
    ///
    /// At `cx.observe(&todo, |_, _, cx| cx.notify())`: The button shows how many are open.
    fn ensure_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ws), Some(area)) = (&self.workspace, &self.terminals) else {
            return;
        };
        let (ws, area, dirs) = (ws.clone(), area.clone(), self.dirs.clone());
        if self.sidebar_root.as_deref() != Some(ws.root()) {
            self.sidebar_root = Some(ws.root().to_path_buf());
            self.sidebar = None;
            let (ws, area, dirs) = (ws.clone(), area.clone(), dirs.clone());
            let visible = !self.diff_state.collapsed;
            let diff = {
                let (ws, area, dirs) = (ws.clone(), area.clone(), dirs.clone());
                cx.new(|cx| DiffSidebar::new(ws, dirs, area, visible, cx))
            };
            self.diff_sub = Some(cx.observe(&diff, |_, _, cx| cx.notify()));
            self.diff_panel = Some(diff);
            let todo = {
                let (ws, area) = (ws.clone(), area.clone());
                cx.new(|cx| TodoPanel::new(ws, area, window, cx))
            };
            todo.update(cx, |p, cx| p.set_visible(self.todo_open, cx));
            self.todo_subs = Some([
                cx.observe(&todo, |_, _, cx| cx.notify()),
                cx.subscribe_in(&todo, window, |this, _, _: &CloseTodo, window, cx| {
                    this.set_todo_open(false, window, cx);
                }),
            ]);
            self.todo_panel = Some(todo);
        }
        let hidden = self.sidebar_state.collapsed;
        area.update(cx, |a, _| a.set_sidebar_hidden(hidden));
        if !self.settings.tickets_enabled {
            self.sidebar = None;
            area.update(cx, |a, acx| a.set_detail_ticket(None, acx));
        } else if self.sidebar.is_none() {
            let days = self.settings.done_retention_days;
            self.sidebar = Some(cx.new(|cx| TicketsSidebar::new(ws, dirs, area, days, window, cx)));
        }
    }

    pub fn diff_panel(&self) -> Option<&Entity<DiffSidebar>> {
        self.diff_panel.as_ref()
    }

    /// At `let _ = self.diff_state.save(&self.dirs);`: A convenience only: a failed write loses the
    /// remembered state.
    pub fn set_diff_panel_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.diff_state.collapsed != collapsed {
            self.diff_state.collapsed = collapsed;
            let _ = self.diff_state.save(&self.dirs);
            if let Some(p) = &self.diff_panel {
                p.update(cx, |p, cx| p.set_visible(!collapsed, cx));
            }
            cx.notify();
        }
    }

    pub fn toggle_diff_panel(&mut self, cx: &mut Context<Self>) {
        self.set_diff_panel_collapsed(!self.diff_state.collapsed, cx);
    }

    #[cfg(test)]
    pub fn todo_panel(&self) -> Option<&Entity<TodoPanel>> {
        self.todo_panel.as_ref()
    }

    /// Opening puts the cursor in the quick-add line; closing gives the focus back.
    pub fn set_todo_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.todo_panel.clone() else {
            return;
        };
        self.todo_open = open;
        panel.update(cx, |p, cx| {
            p.set_visible(open, cx);
            if open {
                p.focus_add(window, cx);
            }
        });
        if !open {
            let terminal = self.terminals.as_ref().and_then(|a| {
                let a = a.read(cx);
                a.view(a.active_terminal(MAIN_WINDOW)?).cloned()
            });
            match terminal {
                Some(view) => window.focus(&view.focus_handle(cx), cx),
                None => window.focus(&self.focus, cx),
            }
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn restore_bar(&self) -> Option<&Entity<RestoreBar>> {
        self.restore_bar.as_ref()
    }

    pub fn sidebar(&self) -> Option<&Entity<TicketsSidebar>> {
        self.sidebar.as_ref()
    }

    pub fn sidebar_collapsed(&self) -> bool {
        self.sidebar_state.collapsed
    }

    /// At `let _ = self.sidebar_state.save(&self.dirs);`: UI state is a convenience; a failed write
    /// only loses the remembered width.
    fn save_sidebar_state(&self) {
        let _ = self.sidebar_state.save(&self.dirs);
    }

    pub fn set_sidebar_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.sidebar_state.collapsed != collapsed {
            self.sidebar_state.collapsed = collapsed;
            self.save_sidebar_state();
            if let Some(area) = &self.terminals {
                area.update(cx, |a, _| a.set_sidebar_hidden(collapsed));
            }
            cx.notify();
        }
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if !self.settings.tickets_enabled {
            return;
        }
        self.set_sidebar_collapsed(!self.sidebar_state.collapsed, cx);
    }

    /// Opens the sidebar (when collapsed) and focuses `target` in it.
    fn focus_sidebar(&mut self, target: FocusTarget, cx: &mut Context<Self>) {
        if self.screen != ScreenKind::Main || !self.settings.tickets_enabled {
            return;
        }
        self.set_sidebar_collapsed(false, cx);
        if let Some(s) = &self.sidebar {
            s.update(cx, |s, cx| s.request_focus(target, cx));
        }
    }

    fn drag_sidebar(&mut self, ev: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if !self.sidebar_drag && !self.diff_drag {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.end_sidebar_drag(cx);
            return;
        }
        if self.sidebar_drag {
            (self.sidebar_state.width, self.sidebar_over) = stretched(ev.position.x.as_f32());
        } else {
            let right = window.viewport_size().width.as_f32() - ev.position.x.as_f32();
            (self.diff_state.width, self.diff_over) = stretched(right);
        }
        cx.notify();
    }

    fn end_sidebar_drag(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.sidebar_drag) {
            self.sidebar_over = 0.0;
            self.save_sidebar_state();
            cx.notify();
        }
        if std::mem::take(&mut self.diff_drag) {
            self.diff_over = 0.0;
            let _ = self.diff_state.save(&self.dirs);
            cx.notify();
        }
    }

    /// The main window's view (its cards popover is reachable through it).
    #[cfg(test)]
    pub fn session_bar(&self) -> Option<&Entity<SessionBar>> {
        self.session_bar.as_ref()
    }

    pub fn main_window(&self) -> Option<&Entity<TerminalWindow>> {
        self.main_terminals.as_ref()
    }

    pub fn terminals(&self) -> Option<&Entity<TerminalArea>> {
        self.terminals.as_ref()
    }

    pub fn screen(&self) -> ScreenKind {
        self.screen
    }

    pub fn workspace(&self) -> Option<&Workspace> {
        self.workspace.as_ref()
    }

    pub fn settings_view(&self) -> Option<&Entity<SettingsView>> {
        self.settings_view.as_ref()
    }

    /// Make `ws` the current Workspace: save its path to Settings and show the main screen.
    pub fn workspace_opened(&mut self, ws: Workspace, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.workspace_path = Some(ws.root().to_path_buf());
        next.id_prefix = ws.prefix().to_string();
        if let Err(e) = next.save_to(&self.dirs) {
            let msg = format!("Could not save settings: {e}");
            self.first_run.update(cx, |v, cx| v.set_error(msg, cx));
            return;
        }
        self.settings = next;
        self.workspace = Some(ws);
        self.screen = ScreenKind::Main;
        self.ensure_terminals(window, cx);
        self.ensure_sidebar(window, cx);
        cx.notify();
    }

    /// Whether the app may quit now; unsaved File tabs and running work ask first.
    ///
    /// At `if !quit && area.read(cx).asking_to_quit()`: The question is above the terminals.
    pub fn confirm_quit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(area) = self.terminals.clone() else {
            return true;
        };
        let quit = area.update(cx, |a, cx| a.confirm_quit(cx));
        if !quit && area.read(cx).asking_to_quit() {
            self.show_main(cx);
        }
        quit
    }

    pub(crate) fn show_main(&mut self, cx: &mut Context<Self>) {
        self.screen = ScreenKind::Main;
        cx.notify();
    }

    /// Lets the window go and Kiln go on: what only this view holds is written out, and the
    /// terminals move to [`background`].
    pub(crate) fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(area) = self.terminals.clone() else {
            return;
        };
        self.window_state = Some(window_state::current(window, cx));
        self.save_window_state();
        self.writes.drain(QUIT_LIMIT);
        if let Some(sidebar) = &self.sidebar {
            sidebar.read(cx).drain_writes();
        }
        if let Some(todo) = &self.todo_panel {
            todo.read(cx).drain_writes();
        }
        area.update(cx, |a, acx| {
            a.enter_background(acx);
            a.announce_background(acx);
        });
        background::keep_area(area, cx);
    }

    /// At `self._subs.truncate(1);`: Keep only the first subscription (first-run); replace any
    /// settings one.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        if self.screen == ScreenKind::Settings {
            return;
        }
        let (dirs, settings, prefix) = (
            self.dirs.clone(),
            self.settings.clone(),
            ws.prefix().to_string(),
        );
        let view = cx.new(|cx| SettingsView::new(dirs, settings, prefix, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this, _, ev: &SettingsEvent, window, cx| match ev {
                SettingsEvent::Saved(s) => this.settings_saved((**s).clone(), window, cx),
                SettingsEvent::Cancelled => this.close_settings(cx),
            },
        );
        self._subs.truncate(1);
        self._subs.push(sub);
        self.settings_view = Some(view);
        self.screen = ScreenKind::Settings;
        cx.notify();
    }

    /// At `if self.workspace.as_ref().map(Workspace::root) …`: Re-open the Workspace when the path
    /// changed; fall back to the old one on failure.
    ///
    /// At `let muted = self.settings.muted;`: The page's copy may be from before the bell was
    /// pressed.
    ///
    /// At `cx.set_global(TerminalFontSize(self.settings.termi …`: Every open terminal measures its
    /// cells again on its next paint; scrollback stays.
    fn settings_saved(&mut self, saved: Settings, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().map(Workspace::root) != saved.workspace_path.as_deref()
            && let Some(path) = &saved.workspace_path
            && let Ok(ws) = Workspace::open(path)
        {
            self.workspace = Some(ws);
        }
        let muted = self.settings.muted;
        let stale = saved.muted != muted;
        self.settings = Settings { muted, ..saved };
        crate::phone::sync(&self.dirs, &mut self.settings, cx);
        if stale {
            self.save_muted(cx);
        }
        cx.set_global(TerminalFontSize(self.settings.terminal_font_size));
        cx.refresh_windows();
        self.ensure_sidebar(window, cx);
        if let Some(s) = &self.sidebar {
            let days = self.settings.done_retention_days;
            s.update(cx, |s, cx| s.set_retention_days(days, cx));
        }
        if let (Some(area), Some(ws)) = (&self.terminals, &self.workspace) {
            let (root, ws, settings) = (ws.root().to_path_buf(), ws.clone(), self.settings.clone());
            area.update(cx, |a, _| {
                a.set_cwd(root);
                a.set_context(ws, settings);
            });
        }
        self.close_settings(cx);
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
                    area.update(cx, |a, cx| a.set_notice(message, cx));
                }
            });
        })
        .detach();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_view = None;
        self._subs.truncate(1);
        self.screen = ScreenKind::Main;
        cx.notify();
    }
}

/// The width to keep for a divider dragged to `raw`, and how far it stretches past it meanwhile.
fn stretched(raw: f32) -> (f32, f32) {
    let width = clamp_sidebar_width(raw);
    let stretched = rubber_clamp(raw, SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH, DIVIDER_STRETCH);
    (
        width,
        if raw.is_finite() {
            stretched - width
        } else {
            0.0
        },
    )
}

impl Focusable for AppView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AppView {
    /// At `let widened = if unfolded`: Unfolded changes need room, but never more than most of the
    /// window.
    ///
    /// At `.occlude()`: Keeps clicks here from moving the window.
    ///
    /// At `.on_close_window`: Linux draws this button itself and skips `on_window_should_close`.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.screen == ScreenKind::FirstRun && !self.focus.contains_focused(window, cx) {
            // Let first-run inputs take focus themselves; only claim it when nothing has it.
            if window.focused(cx).is_none() {
                window.focus(&self.focus, cx);
            }
        }
        let sidebar_width = self
            .sidebar_state
            .width
            .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
            + settle("sidebar-stretch", self.sidebar_over, window, cx);
        let unfolded = self
            .diff_panel
            .as_ref()
            .is_some_and(|p| p.read(cx).is_unfolded());
        let widened = if unfolded {
            UNFOLDED_WIDTH.min(window.viewport_size().width.as_f32() * 0.6)
        } else {
            0.0
        };
        let diff_width =
            self.diff_state.width.max(widened) + settle("diff-stretch", self.diff_over, window, cx);
        let mut heading = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(space::MD)
            .text_size(text::SMALL)
            .child(div().font_weight(FontWeight::BOLD).child("Kiln"));
        let mut actions = None;
        let body = match self.screen {
            ScreenKind::FirstRun => div().size_full().child(self.first_run.clone()),
            ScreenKind::Settings => {
                let mut d = div().size_full();
                if let Some(v) = &self.settings_view {
                    d = d.child(v.clone());
                }
                d
            }
            ScreenKind::Main => {
                let path = self
                    .workspace
                    .as_ref()
                    .map_or(String::new(), |w| w.root().display().to_string());
                let compact = window.viewport_size().width.as_f32() < COMPACT_BELOW;
                let button = |id, icon, label| ToolbarButton::new(id, icon, label).compact(compact);
                let tickets_button = self.settings.tickets_enabled.then(|| {
                    button("toggle-sidebar", "icons/ticket.svg", "Tickets")
                        .active(!self.sidebar_state.collapsed)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
                });
                heading = heading.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(path),
                );
                actions = Some(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(space::XS)
                        .pr(space::SM)
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            button("toggle-search", "icons/search.svg", "Search")
                                .active(
                                    self.main_terminals
                                        .as_ref()
                                        .is_some_and(|t| t.read(cx).search().is_some()),
                                )
                                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                                    if let Some(t) = &this.main_terminals {
                                        let at = ev.position();
                                        t.update(cx, |t, cx| t.press_search(at, window, cx));
                                    }
                                })),
                        )
                        .child(
                            button("toggle-brief", "icons/history.svg", "Catch up")
                                .active(self.main_terminals.as_ref().is_some_and(|t| {
                                    let panel = t.read(cx).cards_panel().read(cx);
                                    panel.showing(PanelTarget::CatchUp, cx)
                                }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(t) = &this.main_terminals {
                                        t.update(cx, |t, cx| t.toggle_catch_up(window, cx));
                                    }
                                })),
                        )
                        .child(
                            button("toggle-diff-panel", "icons/file-diff.svg", "Diff")
                                .active(!self.diff_state.collapsed)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_diff_panel(cx))),
                        )
                        .children(tickets_button)
                        .child(
                            button("toggle-todo", "icons/list-todo.svg", "Todo")
                                .active(self.todo_open)
                                .count(
                                    self.todo_panel
                                        .as_ref()
                                        .map_or(0, |p| p.read(cx).open_count()),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_todo_open(!this.todo_open, window, cx);
                                })),
                        )
                        .child(separator(cx))
                        .child({
                            let (icon, label) = if self.settings.muted {
                                ("icons/bell-off.svg", "Unmute")
                            } else {
                                ("icons/bell.svg", "Mute sounds and notifications")
                            };
                            ToolbarButton::new("toggle-mute", icon, label)
                                .compact(true)
                                .crossfade()
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx)))
                        })
                        .child(
                            ToolbarButton::new("open-settings", "icons/settings.svg", "Settings")
                                .compact(true)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_settings(window, cx)
                                })),
                        ),
                );
                let mut body = screen(cx);
                let mut main = div().flex().flex_1().min_h_0();
                main = main.children(self.session_bar.clone());
                if let (Some(sb), false) = (&self.sidebar, self.sidebar_state.collapsed) {
                    main = main
                        .child(
                            div()
                                .flex_none()
                                .h_full()
                                .w(px(sidebar_width))
                                .child(sb.clone()),
                        )
                        .child(
                            div()
                                .id("sidebar-divider")
                                .flex_none()
                                .h_full()
                                .w(space::XS)
                                .bg(cx.theme().background)
                                .border_l_1()
                                .border_color(cx.theme().border)
                                .cursor_col_resize()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.sidebar_drag = true;
                                        cx.stop_propagation();
                                    }),
                                ),
                        );
                }
                if let Some(t) = &self.main_terminals {
                    main = main.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .children(self.restore_bar.clone())
                            .child(div().flex_1().min_h_0().child(t.clone())),
                    );
                }
                if let (Some(panel), true) = (&self.todo_panel, self.todo_open) {
                    main = main.child(
                        div()
                            .flex_none()
                            .h_full()
                            .w(px(todo_panel::WIDTH))
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .child(panel.clone()),
                    );
                }
                if let (Some(panel), false) = (&self.diff_panel, self.diff_state.collapsed) {
                    main = main
                        .child(
                            div()
                                .id("diff-divider")
                                .flex_none()
                                .h_full()
                                .w(space::XS)
                                .bg(cx.theme().background)
                                .cursor_col_resize()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.diff_drag = true;
                                        cx.stop_propagation();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .h_full()
                                .w(px(diff_width))
                                .child(panel.clone()),
                        );
                }
                body = body.child(main);
                body.child(paint_probe("main"))
            }
        };
        div()
            .id("kiln-root")
            .key_context("KilnApp")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleDiffPanel, _, cx| this.toggle_diff_panel(cx)))
            .on_action(cx.listener(|this, _: &FocusQuickCreate, _, cx| {
                this.focus_sidebar(FocusTarget::Quick, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusFilter, _, cx| {
                this.focus_sidebar(FocusTarget::Filter, cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.drag_sidebar(ev, window, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_sidebar_drag(cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .child(
                TitleBar::new()
                    .bg(cx.theme().title_bar)
                    .on_close_window({
                        let view = cx.entity();
                        move |_, window, cx| {
                            if view.update(cx, |v, cx| v.close_main(window, cx)) {
                                window.remove_window();
                            }
                        }
                    })
                    .child(heading)
                    .children(actions),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_divider_stretches_past_its_limits_and_keeps_the_limit() {
        assert_eq!(stretched(300.0), (300.0, 0.0));
        let (width, over) = stretched(SIDEBAR_MAX_WIDTH + 50.0);
        assert_eq!(width, SIDEBAR_MAX_WIDTH);
        assert!(over > 0.0 && over < 50.0);
        let (width, over) = stretched(SIDEBAR_MIN_WIDTH - 50.0);
        assert_eq!(width, SIDEBAR_MIN_WIDTH);
        assert!(over < 0.0 && over > -50.0);
    }
}
