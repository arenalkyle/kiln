//! Root view: owns Settings and the open Workspace and switches between screens.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, FontWeight, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, Render, Subscription, Task, Window, actions, div, prelude::*,
};
use gpui_component::{ActiveTheme, Theme, TitleBar};
use kiln_core::settings::ThemeChoice;
use kiln_core::ui_state::{DiffSidebarState, SidebarState, WindowState};
use kiln_core::{Dirs, Settings, Workspace};

use crate::background;
use crate::bar_menu::BarMenu;
use crate::diff_sidebar::{DiffSidebar, ToggleDiffPanel};
use crate::first_run::{FirstRunView, Opened};
use crate::ghosts_panel::GhostsPanel;
use crate::notifications::watch_input;
use crate::plan_panel::PlanPanel;
use crate::restore_bar::RestoreBar;
use crate::session_bar::SessionBar;
use crate::settings_view::{Look, SettingsView};
use crate::sidebar::{FocusFilter, FocusQuickCreate, FocusTarget, TicketsSidebar, ToggleSidebar};
use crate::terminal_area::TerminalArea;
use crate::terminal_window::TerminalWindow;
use crate::todo_panel::TodoPanel;
use crate::tokens::{space, text};
use crate::toolbar::COMPACT_BELOW;
use crate::top_bar;
use crate::window_state;
use crate::writes::{QUIT_LIMIT, Writes};
use kiln_core::windows::MAIN_WINDOW;

mod panels;
mod settings_flow;
mod side_panels;
mod terminals;

use settings_flow::load_start;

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
    pub(crate) settings: Settings,
    workspace: Option<Workspace>,
    screen: ScreenKind,
    first_run: Entity<FirstRunView>,
    settings_view: Option<Entity<SettingsView>>,
    /// The unsaved look of the open Settings page, shown in place of the saved one.
    preview: Option<Look>,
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
    side_panels: side_panels::State,
    /// Not remembered: the Todo panel starts closed.
    todo_open: bool,
    ghosts_panel: Option<Entity<GhostsPanel>>,
    /// Not remembered: the Ghosts panel starts closed.
    ghosts_open: bool,
    plan_panel: Option<Entity<PlanPanel>>,
    plan_open: bool,
    sidebar_state: SidebarState,
    diff_panel: Option<Entity<DiffSidebar>>,
    diff_state: DiffSidebarState,
    panels: panels::State,
    terminal_subs: terminals::State,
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
    /// At `_quit: cx.on_app_quit(|this: &mut Self, _|`: Quitting waits for a write of the settings
    /// still queued.
    pub fn new(dirs: Dirs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        background::register(dirs.clone(), window, cx.weak_entity(), cx);
        let living = background::take_area(cx);
        let (mut settings, workspace, notice) = load_start(&dirs, &living, cx);
        let first_run = cx.new(|cx| FirstRunView::new(&settings.id_prefix, notice, window, cx));
        let sub = cx.subscribe_in(&first_run, window, |this, _, ev: &Opened, window, cx| {
            this.workspace_opened(ev.0.clone(), window, cx);
        });
        let screen = if workspace.is_some() {
            ScreenKind::Main
        } else {
            ScreenKind::FirstRun
        };
        let bar_menu = cx.new(BarMenu::new);
        let window_subs = window_subs(&bar_menu, window, cx);
        crate::phone::sync(&dirs, &mut settings, cx);
        let sidebar_state = SidebarState::load(&dirs);
        let diff_state = DiffSidebarState::load(&dirs);
        let panels = panels::State::new(&dirs, cx);
        let mut this = Self {
            dirs,
            settings,
            workspace,
            screen,
            first_run,
            settings_view: None,
            preview: None,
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
            side_panels: Default::default(),
            todo_open: false,
            ghosts_panel: None,
            ghosts_open: false,
            plan_panel: None,
            plan_open: false,
            sidebar_state,
            diff_panel: None,
            diff_state,
            panels,
            terminal_subs: Default::default(),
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

    fn claim_first_run_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == ScreenKind::FirstRun && !self.focus.contains_focused(window, cx) {
            // Let first-run inputs take focus themselves; only claim it when nothing has it.
            if window.focused(cx).is_none() {
                window.focus(&self.focus, cx);
            }
        }
    }

    fn path_label(&self, cx: &mut Context<Self>) -> Div {
        let path = self
            .workspace
            .as_ref()
            .map_or(String::new(), |w| w.root().display().to_string());
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(cx.theme().muted_foreground)
            .child(path)
    }

    /// At `.on_close_window`: Linux draws this button itself and skips `on_window_should_close`.
    fn title_bar(&self, heading: Div, actions: Option<Div>, cx: &mut Context<Self>) -> TitleBar {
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
            .children(actions)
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

    /// `Settings` while the page is open, as a column or over the whole window.
    pub fn screen(&self) -> ScreenKind {
        match self.screen {
            ScreenKind::Main if self.settings_view.is_some() => ScreenKind::Settings,
            screen => screen,
        }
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
        if let Some(plan) = &self.plan_panel {
            plan.read(cx).drain_writes();
        }
        area.update(cx, |a, acx| {
            a.enter_background(acx);
            a.announce_background(acx);
        });
        background::keep_area(area, cx);
    }
}

fn window_subs(
    bar_menu: &Entity<BarMenu>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> [Subscription; 5] {
    let mut seen = window.appearance();
    [
        cx.subscribe_in(bar_menu, window, |this, _, entry, window, cx| {
            this.choose_bar_entry(entry.clone(), window, cx);
        }),
        cx.observe_window_bounds(window, AppView::window_moved),
        // gpui also calls this once as the window opens, where nothing has changed.
        cx.observe_window_appearance(window, move |this: &mut AppView, window, cx| {
            let changed = std::mem::replace(&mut seen, window.appearance()) != seen;
            if changed && this.theme_shown() == ThemeChoice::System {
                Theme::sync_system_appearance(Some(window), cx);
            }
        }),
        cx.observe_window_activation(window, |this: &mut AppView, window, cx| {
            if !window.is_window_active() {
                this.top_abandon(cx);
            }
        }),
        cx.on_app_quit(|this: &mut AppView, _| {
            this.save_window_state();
            std::future::ready(())
        }),
    ]
}

impl Focusable for AppView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AppView {
    /// At `.occlude()`: Keeps clicks here from moving the window.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.renders += 1;
        }
        self.claim_first_run_focus(window, cx);
        let (columns, stretches) = self.lay_out(window, cx);
        let full = self.settings_full_page(cx);
        if let Some(area) = &self.terminals {
            let covered = full || self.screen == ScreenKind::FirstRun;
            area.update(cx, |a, cx| a.cover_main(covered, cx));
        }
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
            _ if full => self.settings_body(),
            _ => {
                let compact = window.viewport_size().width.as_f32() < COMPACT_BELOW;
                heading = heading.child(self.path_label(cx));
                actions = Some(self.top_actions(&columns, compact, cx));
                self.main_body(&columns, stretches, cx)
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
            .child(self.title_bar(heading, actions, cx))
            .child(div().flex_1().min_h_0().child(body))
            .child(self.bar_menu.clone());
        self.sync_bar_menu(cx);
        match &self.terminals {
            Some(area) => watch_input(root, area),
            None => root,
        }
    }
}
