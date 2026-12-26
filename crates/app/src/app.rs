//! Root view: owns Settings and the open Workspace and switches between screens.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render, Subscription, Task, Window,
    actions, div, prelude::*, px,
};
use gpui_component::{ActiveTheme, Theme, TitleBar};
use kiln_core::recent_folders::FolderChange;
#[cfg(test)]
use kiln_core::settings::PanelSides;
use kiln_core::settings::{Side, ThemeChoice};
use kiln_core::ui_state::{
    DiffSidebarState, PanelWidths, SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MIN_WIDTH, SidebarState,
    WindowState, load_panel_order, save_panel_order,
};
use kiln_core::{Dirs, Settings, Workspace};

use crate::background;
use crate::bar_menu::{self, BarMenu, MenuEntry};
use crate::diff_sidebar::{DiffSidebar, ToggleDiffPanel};
use crate::first_run::{FirstRunView, Opened};
use crate::ghosts_panel::{GhostsEvent, GhostsPanel};
use crate::motion::{rubber_clamp, settle};
use crate::notifications::watch_input;
use crate::panel_sides::{
    Column, Columns, Panel, Share, arrange, closed, dragged, dragged_width, even, fits, limit,
    opened, opening_order,
};
use crate::restore_bar::RestoreBar;
use crate::session_bar::SessionBar;
use crate::settings_view::{SettingsEvent, SettingsView};
use crate::sidebar::{FocusFilter, FocusQuickCreate, FocusTarget, TicketsSidebar, ToggleSidebar};
use crate::terminal_area::{AreaEvent, TerminalArea};
use crate::terminal_view::TerminalFontSize;
use crate::terminal_window::TerminalWindow;
use crate::todo_panel::{CloseTodo, TodoPanel};
use crate::tokens::{space, text};
use crate::toolbar::COMPACT_BELOW;
use crate::top_bar;
use crate::ui::{paint_probe, screen};
use crate::window_state;
use crate::writes::{QUIT_LIMIT, Writes};
use kiln_core::windows::MAIN_WINDOW;

actions!(kiln, [OpenSettings]);

/// The window is written this long after it last moved or was resized.
const WINDOW_SAVE_AFTER: std::time::Duration = std::time::Duration::from_millis(500);
/// Room a divider stretches into past its least or greatest width.
pub(crate) const DIVIDER_STRETCH: f32 = 96.0;
const KEY_STEP: f32 = 16.0;

struct Drag {
    panel: Panel,
    over: f32,
}

fn place(columns: &Columns, panel: Panel) -> Option<(Side, f32, Option<Panel>)> {
    [Side::Left, Side::Right].into_iter().find_map(|side| {
        let list = columns.side(side);
        let at = list.iter().position(|c| c.panel == panel)?;
        let outer = list[..at].iter().map(|c| c.width + c.panel.divider()).sum();
        Some((side, outer, list.get(at + 1).map(|c| c.panel)))
    })
}

/// Where a panel's focus handle is in `AppView::panel_focus`.
fn slot(panel: Panel) -> usize {
    match panel {
        Panel::Diff => 1,
        Panel::Todo => 2,
        Panel::Ghosts => 3,
        _ => 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScreenKind {
    FirstRun,
    Main,
    Settings,
}

pub struct AppView {
    dirs: Dirs,
    pub(crate) settings: Settings,
    workspace: Option<Workspace>,
    screen: ScreenKind,
    first_run: Entity<FirstRunView>,
    settings_view: Option<Entity<SettingsView>>,
    pub(crate) terminals: Option<Entity<TerminalArea>>,
    pub(crate) main_terminals: Option<Entity<TerminalWindow>>,
    pub(crate) top_drag: Option<top_bar::Drag>,
    pub(crate) top_focus: Vec<FocusHandle>,
    pub(crate) bar_menu: Entity<BarMenu>,
    pub(crate) top_bounds: Rc<RefCell<HashMap<top_bar::TopItem, gpui::Bounds<gpui::Pixels>>>>,
    #[cfg(test)]
    pub(crate) renders: usize,
    session_bar: Option<Entity<SessionBar>>,
    restore_bar: Option<Entity<RestoreBar>>,
    /// Only while Settings has Tickets on.
    sidebar: Option<Entity<TicketsSidebar>>,
    pub(crate) todo_panel: Option<Entity<TodoPanel>>,
    todo_subs: Option<[Subscription; 2]>,
    /// Not remembered: the Todo panel starts closed.
    todo_open: bool,
    ghosts_panel: Option<Entity<GhostsPanel>>,
    ghosts_subs: Option<[Subscription; 2]>,
    /// Not remembered: the Ghosts panel starts closed.
    ghosts_open: bool,
    /// The Workspace the diff panel, Todo panel and ticket sidebar were made for.
    sidebar_root: Option<PathBuf>,
    sidebar_state: SidebarState,
    diff_panel: Option<Entity<DiffSidebar>>,
    diff_sub: Option<Subscription>,
    diff_state: DiffSidebarState,
    panel_widths: PanelWidths,
    drag: Option<Drag>,
    handle_focus: [FocusHandle; 4],
    /// Tickets, diff, Todo and Ghosts, the one opened longest ago first.
    panel_order: Vec<Panel>,
    /// What holds each of them, by [`slot`], to see whether one that gives way has the keyboard.
    panel_focus: [FocusHandle; 4],
    /// The panels drawn last.
    drawn_panels: Vec<Panel>,
    /// The main window's width as last drawn; endless before that.
    window_width: f32,
    /// The Session bar's width as last drawn.
    bar_width: Rc<Cell<f32>>,
    panel_sub: Option<Subscription>,
    area_sub: Option<Subscription>,
    /// The main window as last seen, until it is written.
    window_state: Option<WindowState>,
    window_save: Task<()>,
    focus: FocusHandle,
    /// Writes of the settings file from outside the Settings page.
    writes: Writes,
    _quit: Subscription,
    _window_subs: [Subscription; 5],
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
        crate::terminal_area::apply_shortcuts(cx, &settings.shortcuts);
        if settings.theme != ThemeChoice::System {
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
        let first_run = cx.new(|cx| FirstRunView::new(&settings.id_prefix, notice, window, cx));
        let sub = cx.subscribe_in(&first_run, window, |this, _, ev: &Opened, window, cx| {
            this.workspace_opened(ev.0.clone(), window, cx);
        });
        let screen = if workspace.is_some() {
            ScreenKind::Main
        } else {
            ScreenKind::FirstRun
        };
        let mut seen = window.appearance();
        let bar_menu = cx.new(BarMenu::new);
        let window_subs = [
            cx.subscribe_in(&bar_menu, window, |this, _, entry, window, cx| {
                this.choose_bar_entry(entry.clone(), window, cx);
            }),
            cx.observe_window_bounds(window, Self::window_moved),
            // gpui also calls this once as the window opens, where nothing has changed.
            cx.observe_window_appearance(window, move |this: &mut Self, window, cx| {
                let changed = std::mem::replace(&mut seen, window.appearance()) != seen;
                if changed && this.settings.theme == ThemeChoice::System {
                    Theme::sync_system_appearance(Some(window), cx);
                }
            }),
            cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                if !window.is_window_active() {
                    this.top_abandon(cx);
                }
            }),
            cx.on_app_quit(|this: &mut Self, _| {
                this.save_window_state();
                std::future::ready(())
            }),
        ];
        crate::phone::sync(&dirs, &mut settings, cx);
        let sidebar_state = SidebarState::load(&dirs);
        let diff_state = DiffSidebarState::load(&dirs);
        let panel_order = opening_order(&load_panel_order(&dirs));
        let panel_widths = PanelWidths::load(&dirs);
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
            top_drag: None,
            top_focus: top_bar::TOP_ITEMS
                .iter()
                .map(|_| cx.focus_handle().tab_index(0).tab_stop(true))
                .collect(),
            bar_menu,
            top_bounds: Default::default(),
            #[cfg(test)]
            renders: 0,
            todo_subs: None,
            todo_open: false,
            ghosts_panel: None,
            ghosts_subs: None,
            ghosts_open: false,
            sidebar_root: None,
            sidebar_state,
            diff_panel: None,
            diff_sub: None,
            diff_state,
            panel_widths,
            drag: None,
            handle_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            panel_order,
            panel_focus: std::array::from_fn(|_| cx.focus_handle()),
            drawn_panels: Vec::new(),
            window_width: f32::INFINITY,
            bar_width: Rc::new(Cell::new(0.0)),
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
                crate::phone::api::attach(&area, cx);
                self.attach_terminals(area, window, cx);
            }
        }
    }

    /// Builds the main window's views onto `area`.
    ///
    /// At `self.area_sub = Some(cx.subscribe_in(&area, window, …`: A header chip's "Open ticket"
    /// shows the sidebar (the sidebar opens the detail).
    ///
    /// At `cx.defer(|cx| background::show(cx).detach());`: Asked from a detached window, the
    /// question is behind it.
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
        self.area_sub = Some(cx.subscribe_in(&area, window, |this, _, ev, window, cx| {
            if let AreaEvent::StatusBarText(size) = *ev {
                this.change_settings(|s| s.status_bar_text = size, window, cx);
                if this.settings.status_bar_text == size
                    && let Some(page) = &this.settings_view
                {
                    page.update(cx, |p, cx| p.take_status_text(size, cx));
                }
            }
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
            if let AreaEvent::BarChoice(entry) = ev {
                this.choose_bar_entry(entry.clone(), window, cx);
            }
            if let AreaEvent::Folders(change) = ev {
                this.save_folders(change.clone(), cx);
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
            let ghosts = {
                let area = area.clone();
                cx.new(|cx| GhostsPanel::new(area, cx))
            };
            self.ghosts_subs = Some([
                // The button follows the Ghosts.
                cx.observe(&area, |_, _, cx| cx.notify()),
                cx.subscribe_in(&ghosts, window, {
                    let area = area.clone();
                    move |this, _, event, window, cx| match event {
                        GhostsEvent::Close => this.set_ghosts_open(false, window, cx),
                        GhostsEvent::Settings => this.open_settings(window, cx),
                        GhostsEvent::Open(ticket) => {
                            area.update(cx, |a, cx| a.open_ghost(MAIN_WINDOW, ticket, cx));
                        }
                        GhostsEvent::SetOn(_)
                        | GhostsEvent::SetBuild(_)
                        | GhostsEvent::SetReview(_) => {
                            this.change_settings(
                                |s| match event {
                                    GhostsEvent::SetOn(on) => s.ghosts.on = *on,
                                    GhostsEvent::SetBuild(model) => {
                                        s.models.build.clone_from(model);
                                    }
                                    GhostsEvent::SetReview(model) => {
                                        s.models.review.clone_from(model);
                                    }
                                    _ => {}
                                },
                                window,
                                cx,
                            );
                            area.update(cx, |_, cx| cx.notify());
                        }
                    }
                }),
            ]);
            self.ghosts_panel = Some(ghosts);
        }
        if let Some(todo) = &self.todo_panel {
            let side = self.settings.panel_sides.todo;
            todo.update(cx, |p, cx| p.set_side(side, cx));
        }
        if let Some(ghosts) = &self.ghosts_panel {
            let side = self.settings.panel_sides.ghosts;
            ghosts.update(cx, |p, cx| p.set_side(side, cx));
        }
        if !self.settings.tickets_enabled {
            self.sidebar = None;
            area.update(cx, |a, acx| a.set_detail_ticket(None, acx));
        } else if self.sidebar.is_none() {
            let days = self.settings.done_retention_days;
            self.sidebar = Some(cx.new(|cx| TicketsSidebar::new(ws, dirs, area, days, window, cx)));
        }
        self.sync_sidebar_hidden(&self.columns(), cx);
    }

    pub fn diff_panel(&self) -> Option<&Entity<DiffSidebar>> {
        self.diff_panel.as_ref()
    }

    /// At `let _ = self.diff_state.save(&self.dirs);`: A convenience only: a failed write loses the
    /// remembered state.
    pub fn set_diff_panel_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if !collapsed {
            self.bump(Panel::Diff, cx);
        }
        if self.diff_state.collapsed != collapsed {
            let present = self.diff_panel.is_some();
            if present {
                self.reshare(Panel::Diff, !collapsed);
            }
            self.diff_state.collapsed = collapsed;
            let _ = self.diff_state.save(&self.dirs);
            if let Some(p) = &self.diff_panel {
                p.update(cx, |p, cx| p.set_visible(!collapsed, cx));
            }
            if present {
                self.save_widths(cx);
            }
            cx.notify();
        }
    }

    pub fn toggle_diff_panel(&mut self, cx: &mut Context<Self>) {
        self.set_diff_panel_collapsed(self.shown(Panel::Diff), cx);
    }

    /// Makes `panel` the newest, so that another gives way to it in a narrow window.
    fn bump(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if self.panel_order.last() == Some(&panel) {
            return;
        }
        self.panel_order.retain(|p| *p != panel);
        self.panel_order.push(panel);
        let names: Vec<_> = self.panel_order.iter().map(|p| p.name()).collect();
        let _ = save_panel_order(&self.dirs, &names);
        cx.notify();
    }

    fn is_open(&self, panel: Panel) -> bool {
        match panel {
            Panel::Tickets => self.sidebar.is_some() && !self.sidebar_state.collapsed,
            Panel::Diff => self.diff_panel.is_some() && !self.diff_state.collapsed,
            Panel::Todo => self.todo_panel.is_some() && self.todo_open,
            Panel::Ghosts => self.ghosts_panel.is_some() && self.ghosts_open,
            Panel::Sessions => false,
        }
    }

    fn share_of(&self, panel: Panel) -> Share {
        let (width, had) = self
            .panel_widths
            .0
            .get(panel.name())
            .copied()
            .unwrap_or((SIDEBAR_DEFAULT_WIDTH, SIDEBAR_DEFAULT_WIDTH));
        Share { width, had }
    }

    fn open_shares(&self) -> Vec<(Panel, Share)> {
        self.panel_order
            .iter()
            .filter(|&&panel| self.is_open(panel))
            .map(|&panel| (panel, self.share_of(panel)))
            .collect()
    }

    fn shown_shares(&self, columns: &Columns) -> Vec<(Panel, Share)> {
        let mut shares = self.open_shares();
        shares.retain(|(panel, _)| columns.contains(*panel));
        shares
    }

    fn keep(&mut self, shares: &[(Panel, Share)]) {
        for (panel, share) in shares {
            let pair = (share.width, share.had);
            self.panel_widths.0.insert(panel.name().to_owned(), pair);
        }
    }

    fn bar(&self) -> Option<f32> {
        self.session_bar.is_some().then(|| self.bar_width.get())
    }

    fn limit_for(&self, panels: usize) -> f32 {
        limit(self.window_width, self.bar().unwrap_or(0.0), panels)
    }

    fn reshare(&mut self, panel: Panel, open: bool) {
        let shares = if open {
            let others = self.open_shares();
            let bar = self.bar().unwrap_or(0.0);
            let count = fits(self.window_width, bar, others.len() + 1);
            let saved = self.share_of(panel).had;
            opened(&others, panel, saved, self.limit_for(count))
        } else {
            closed(&self.shown_shares(&self.columns()), panel)
        };
        self.keep(&shares);
    }

    fn save_widths(&mut self, cx: &mut Context<Self>) {
        let widths = self.panel_widths.clone();
        let Some(turn) = self.writes.begin("panel-widths", &format!("{widths:?}")) else {
            return;
        };
        let id = turn.id;
        let dirs = self.dirs.clone();
        let job = cx.background_spawn(turn.run(move || widths.save(&dirs)));
        cx.spawn(async move |this, cx| {
            let _ = job.await;
            let _ = this.update(cx, |this, _| this.writes.finish(id));
        })
        .detach();
    }

    /// The columns of the main window beside the terminals.
    fn columns(&self) -> Columns {
        arrange(
            &self.settings.panel_sides,
            self.bar(),
            &self.open_shares(),
            self.window_width,
        )
    }

    #[cfg(test)]
    pub fn columns_for_test(&self) -> Columns {
        self.columns()
    }

    #[cfg(test)]
    pub fn handle_focus_for_test(&self, panel: Panel) -> FocusHandle {
        self.handle_focus[slot(panel)].clone()
    }

    /// `[panel_sides]` as if saved in Settings.
    #[cfg(test)]
    pub fn set_panel_sides(
        &mut self,
        sides: PanelSides,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.settings.clone();
        next.panel_sides = sides;
        self.settings_saved(next, window, cx);
    }

    /// Whether `panel` is open and there is room for it.
    pub(crate) fn shown(&self, panel: Panel) -> bool {
        self.columns().contains(panel)
    }

    /// The active terminal takes the keyboard, or the window itself when there is none.
    fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        let terminal = self.terminals.as_ref().and_then(|a| {
            let a = a.read(cx);
            a.view(a.active_terminal(MAIN_WINDOW)?).cloned()
        });
        match terminal {
            Some(view) => window.focus(&view.focus_handle(cx), cx),
            None => window.focus(&self.focus, cx),
        }
    }

    /// A panel closed for room is as hidden as a closed one, so it stops polling at the open rate.
    fn sync_visible(&self, columns: &Columns, cx: &mut Context<Self>) {
        if let Some(diff) = &self.diff_panel {
            let seen = columns.contains(Panel::Diff);
            diff.update(cx, |p, cx| p.set_visible(seen, cx));
        }
        if let Some(todo) = &self.todo_panel {
            let seen = columns.contains(Panel::Todo);
            if todo.read(cx).is_visible() != seen {
                todo.update(cx, |p, cx| p.set_visible(seen, cx));
            }
        }
        self.sync_sidebar_hidden(columns, cx);
    }

    /// Tells the terminal area whether the Tickets panel is off screen, closed or out of room.
    /// Without a panel it follows the remembered collapsed state.
    fn sync_sidebar_hidden(&self, columns: &Columns, cx: &mut Context<Self>) {
        if let Some(area) = &self.terminals {
            let hidden = match self.sidebar {
                Some(_) => !columns.contains(Panel::Tickets),
                None => self.sidebar_state.collapsed,
            };
            area.update(cx, |a, _| a.set_sidebar_hidden(hidden));
        }
    }

    /// One panel with its resize handle and border on the side of the terminals.
    fn column(
        &self,
        column: Column,
        side: Side,
        stretch: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let width = column.width + stretch;
        let left = side == Side::Left;
        let border = cx.theme().border;
        let handle_focus = self.handle_focus.get(slot(column.panel));
        let slot = || {
            div()
                .flex_none()
                .h_full()
                .w(px(width))
                .track_focus(&self.panel_focus[slot(column.panel)])
        };
        let bordered = || {
            let slot = slot().border_color(border);
            if left {
                slot.border_r_1()
            } else {
                slot.border_l_1()
            }
        };
        let ring = cx.theme().ring;
        let handle = |id: &'static str, name: &'static str| {
            div()
                .id(id)
                .role(Role::Splitter)
                .aria_label(name)
                .when_some(handle_focus, |d, focus| d.track_focus(focus))
                .flex_none()
                .h_full()
                .w(px(column.panel.divider()))
                .bg(cx.theme().background)
                .focus_visible(move |d| d.bg(ring))
                .cursor_col_resize()
        };
        let (panel, handle) = match column.panel {
            Panel::Tickets => {
                let Some(sidebar) = &self.sidebar else {
                    return Vec::new();
                };
                let handle = handle("sidebar-divider", "Resize Tickets").border_color(border);
                let handle = if left {
                    handle.border_l_1()
                } else {
                    handle.border_r_1()
                };
                (slot().child(sidebar.clone()), handle)
            }
            Panel::Diff => {
                let Some(diff) = &self.diff_panel else {
                    return Vec::new();
                };
                let handle = handle("diff-divider", "Resize Diff");
                (bordered().child(diff.clone()), handle)
            }
            Panel::Todo => {
                let Some(todo) = &self.todo_panel else {
                    return Vec::new();
                };
                let handle = handle("todo-divider", "Resize Todo");
                (bordered().child(todo.clone()), handle)
            }
            Panel::Sessions => {
                let Some(bar) = &self.session_bar else {
                    return Vec::new();
                };
                let (seen, view) = (self.bar_width.clone(), cx.entity());
                let measured = div()
                    .flex_none()
                    .h_full()
                    .on_children_prepainted(move |bounds, _, cx| {
                        let now = bounds.first().map_or(0.0, |b| b.size.width.as_f32());
                        if seen.replace(now) != now {
                            let view = view.clone();
                            cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
                        }
                    })
                    .child(bar.clone());
                return vec![measured.into_any_element()];
            }
            Panel::Ghosts => {
                let Some(ghosts) = &self.ghosts_panel else {
                    return Vec::new();
                };
                let handle = handle("ghosts-divider", "Resize Ghosts");
                (bordered().child(ghosts.clone()), handle)
            }
        };
        let panel = panel.into_any_element();
        let resized = column.panel;
        let handle = handle
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if ev.click_count == 2 {
                        this.share_evenly(cx);
                    } else {
                        this.drag = Some(Drag {
                            panel: resized,
                            over: 0.0,
                        });
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                this.handle_key(resized, ev, cx);
            }))
            .into_any_element();
        if left {
            vec![panel, handle]
        } else {
            vec![handle, panel]
        }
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
        if open {
            self.bump(Panel::Todo, cx);
        }
        if self.todo_open != open {
            self.reshare(Panel::Todo, open);
            self.todo_open = open;
            self.save_widths(cx);
        }
        panel.update(cx, |p, cx| {
            p.set_visible(open, cx);
            if open {
                p.focus_add(window, cx);
            }
        });
        if !open {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn ghosts_panel(&self) -> Option<&Entity<GhostsPanel>> {
        self.ghosts_panel.as_ref()
    }

    pub fn set_ghosts_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open {
            self.bump(Panel::Ghosts, cx);
        }
        if self.ghosts_open != open {
            let present = self.ghosts_panel.is_some();
            if present {
                self.reshare(Panel::Ghosts, open);
            }
            self.ghosts_open = open;
            if present {
                self.save_widths(cx);
            }
        }
        if !open {
            self.focus_terminal(window, cx);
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
    /// only loses the remembered state.
    fn save_sidebar_state(&self) {
        let _ = self.sidebar_state.save(&self.dirs);
    }

    pub fn set_sidebar_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if !collapsed {
            self.bump(Panel::Tickets, cx);
        }
        if self.sidebar_state.collapsed != collapsed {
            let present = self.sidebar.is_some();
            if present {
                self.reshare(Panel::Tickets, !collapsed);
            }
            self.sidebar_state.collapsed = collapsed;
            self.save_sidebar_state();
            if present {
                self.save_widths(cx);
            }
            self.sync_sidebar_hidden(&self.columns(), cx);
            cx.notify();
        }
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if !self.settings.tickets_enabled {
            return;
        }
        self.set_sidebar_collapsed(self.shown(Panel::Tickets), cx);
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

    fn drag_panel(&mut self, ev: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some(panel) = self.drag.as_ref().map(|d| d.panel) else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.end_drag(cx);
            return;
        }
        let columns = self.columns();
        let Some((side, outer, neighbour)) = place(&columns, panel) else {
            return;
        };
        let window_width = window.viewport_size().width.as_f32();
        let raw = dragged_width(side, ev.position.x.as_f32(), window_width, outer);
        let over = self.resize(&columns, panel, neighbour, raw);
        if let Some(drag) = &mut self.drag {
            drag.over = over;
        }
        cx.notify();
    }

    fn resize(
        &mut self,
        columns: &Columns,
        panel: Panel,
        neighbour: Option<Panel>,
        raw: f32,
    ) -> f32 {
        let shown = self.shown_shares(columns);
        let limit = self.limit_for(shown.len());
        let width_of = |shares: &[(Panel, Share)]| {
            let found = shares.iter().find(|(p, _)| *p == panel);
            found.map_or(SIDEBAR_MIN_WIDTH, |(_, s)| s.width)
        };
        let most = width_of(&dragged(&shown, panel, neighbour, f32::MAX, limit));
        let (width, over) = stretched(raw, most);
        self.keep(&dragged(&shown, panel, neighbour, width, limit));
        over
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            self.save_widths(cx);
            cx.notify();
        }
    }

    fn share_evenly(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown_shares(&self.columns());
        let shares = even(&shown, self.limit_for(shown.len()));
        self.keep(&shares);
        self.save_widths(cx);
        cx.notify();
    }

    fn handle_key(&mut self, panel: Panel, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let step = match ev.keystroke.key.as_str() {
            "left" => -KEY_STEP,
            "right" => KEY_STEP,
            "enter" => {
                cx.stop_propagation();
                self.share_evenly(cx);
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let columns = self.columns();
        let Some((side, _, neighbour)) = place(&columns, panel) else {
            return;
        };
        let width = columns
            .side(side)
            .iter()
            .find(|c| c.panel == panel)
            .map_or(SIDEBAR_MIN_WIDTH, |c| c.width);
        let grow = if side == Side::Left { step } else { -step };
        self.resize(&columns, panel, neighbour, width + grow);
        self.save_widths(cx);
        cx.notify();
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
        if let Some(area) = &self.terminals {
            view.update(cx, |v, cx| v.watch_sessions(area, cx));
        }
        let sub = cx.subscribe_in(
            &view,
            window,
            |this, _, ev: &SettingsEvent, window, cx| match ev {
                SettingsEvent::Saved(s) => this.settings_saved((**s).clone(), window, cx),
                SettingsEvent::Cancelled => this.close_settings(cx),
                SettingsEvent::AccountsChanged {
                    accounts,
                    folder_accounts,
                    first_account_name,
                } => {
                    this.settings
                        .first_account_name
                        .clone_from(first_account_name);
                    this.accounts_changed(accounts.clone(), folder_accounts.clone(), cx);
                }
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
        self.apply_settings(saved, window, cx);
        self.close_settings(cx);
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
        if saved.theme != self.settings.theme {
            crate::tokens::apply_theme(saved.theme, cx);
        }
        self.settings = Settings { muted, ..saved };
        crate::phone::sync(&self.dirs, &mut self.settings, cx);
        if stale {
            self.save_muted(cx);
        }
        cx.set_global(TerminalFontSize(self.settings.terminal_font_size));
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
        let before = self.settings.clone();
        self.change_settings(|s| bar_menu::apply(&entry, s), window, cx);
        if self.settings != before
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
    ) {
        let saved = Settings::load_from(&self.dirs).and_then(|mut settings| {
            f(&mut settings);
            settings.save_to(&self.dirs)?;
            Ok(settings)
        });
        match saved {
            Ok(settings) => {
                let _ = kiln_core::savings::observe(&self.dirs, &settings);
                self.apply_settings(settings, window, cx);
            }
            Err(e) => {
                if let Some(area) = &self.terminals {
                    let message = format!("Could not save settings: {e}");
                    area.update(cx, |a, cx| a.set_notice(message, cx));
                }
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
    fn save_folders(&mut self, change: FolderChange, cx: &mut Context<Self>) {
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
                    area.update(cx, |a, cx| a.set_notice(message, cx));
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
/// `max` is the most the panel can take.
fn stretched(raw: f32, max: f32) -> (f32, f32) {
    let max = max.max(SIDEBAR_MIN_WIDTH);
    let width = raw.clamp(SIDEBAR_MIN_WIDTH, max);
    let stretched = rubber_clamp(raw, SIDEBAR_MIN_WIDTH, max, DIVIDER_STRETCH);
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
    /// At `.occlude()`: Keeps clicks here from moving the window.
    ///
    /// At `.on_close_window`: Linux draws this button itself and skips `on_window_should_close`.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        if self.screen == ScreenKind::FirstRun && !self.focus.contains_focused(window, cx) {
            // Let first-run inputs take focus themselves; only claim it when nothing has it.
            if window.focused(cx).is_none() {
                window.focus(&self.focus, cx);
            }
        }
        let stretches = [Panel::Tickets, Panel::Diff, Panel::Todo, Panel::Ghosts].map(|panel| {
            let held = self.drag.as_ref().filter(|d| d.panel == panel);
            let over = held.map_or(0.0, |d| d.over);
            settle(("panel-stretch", slot(panel)), over, window, cx)
        });
        self.window_width = window.viewport_size().width.as_f32();
        let columns = self.columns();
        let drawn: Vec<Panel> = columns.all().map(|c| c.panel).collect();
        let gave_way = self.drawn_panels.iter().any(|&p| {
            !drawn.contains(&p)
                && p != Panel::Sessions
                && (self.panel_focus[slot(p)].contains_focused(window, cx)
                    || self.handle_focus[slot(p)].is_focused(window))
        });
        if gave_way {
            self.focus_terminal(window, cx);
        }
        self.drawn_panels = drawn;
        self.sync_visible(&columns, cx);
        let stretch = |list: &[Column], at: usize| {
            let own = |c: &Column| match c.panel {
                Panel::Sessions => 0.0,
                panel => stretches[slot(panel)],
            };
            own(&list[at]) - at.checked_sub(1).map_or(0.0, |outer| own(&list[outer]))
        };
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
                heading = heading.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(cx.theme().muted_foreground)
                        .child(path),
                );
                actions = Some(self.top_actions(&columns, compact, cx));
                let mut body = screen(cx);
                let mut main = div().flex().flex_1().min_h_0();
                for (at, &column) in columns.left.iter().enumerate() {
                    let over = stretch(&columns.left, at);
                    main = main.children(self.column(column, Side::Left, over, cx));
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
                for (at, &column) in columns.right.iter().enumerate().rev() {
                    let over = stretch(&columns.right, at);
                    main = main.children(self.column(column, Side::Right, over, cx));
                }
                body = body.child(main);
                body.child(paint_probe("main"))
            }
        };
        let root = div()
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
                this.drag_panel(ev, window, cx);
                this.top_drag_move(ev, None, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.end_drag(cx);
                    this.top_release(window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.top_release_outside(ev, window, cx);
                }),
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
                    .when(actions.is_some(), |bar| {
                        bar.child(self.with_top_menu(div().absolute().inset_0(), None, cx))
                    })
                    .child(heading)
                    .children(actions),
            )
            .child(div().flex_1().min_h_0().child(body))
            .child(self.bar_menu.clone());
        if self.bar_menu.read(cx).is_open() {
            let settings = self.settings.clone();
            self.bar_menu.update(cx, |menu, _| menu.sync(settings));
        }
        match &self.terminals {
            Some(area) => watch_input(root, area),
            None => root,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_divider_stretches_past_its_limits_and_keeps_the_limit() {
        let stretched_freely = |raw| stretched(raw, f32::INFINITY);
        assert_eq!(stretched_freely(300.0), (300.0, 0.0));
        assert_eq!(stretched_freely(5000.0), (5000.0, 0.0));
        let (width, over) = stretched_freely(SIDEBAR_MIN_WIDTH - 50.0);
        assert_eq!(width, SIDEBAR_MIN_WIDTH);
        assert!(over < 0.0 && over > -50.0);
        let (width, over) = stretched(500.0, 400.0);
        assert_eq!(width, 400.0);
        assert!(over > 0.0, "it stretches past the terminals' room");
    }
}
