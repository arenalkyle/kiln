use std::path::PathBuf;

use gpui::{Context, Entity, Subscription, Window, prelude::*};
use kiln_core::windows::MAIN_WINDOW;

use super::{AppView, ScreenKind};
use crate::diff_sidebar::DiffSidebar;
use crate::ghosts_panel::{GhostsEvent, GhostsPanel};
use crate::panel_sides::Panel;
use crate::plan_panel::{ClosePlan, PlanPanel};
#[cfg(test)]
use crate::restore_bar::RestoreBar;
use crate::sidebar::{FocusTarget, TicketsSidebar};
use crate::todo_panel::{CloseTodo, TodoPanel};

#[derive(Default)]
pub(super) struct State {
    pub(super) todo_subs: Option<[Subscription; 2]>,
    pub(super) ghosts_subs: Option<[Subscription; 2]>,
    pub(super) plan_sub: Option<Subscription>,
    /// The Workspace the diff panel, Todo panel and ticket sidebar were made for.
    pub(super) sidebar_root: Option<PathBuf>,
    pub(super) diff_sub: Option<Subscription>,
}

impl AppView {
    /// Creates the diff and Todo panels for the open Workspace (again when the Workspace changed)
    /// and, while Tickets are on, the ticket sidebar; turning Tickets off drops the sidebar.
    ///
    /// At `cx.observe(&todo, |_, _, cx| cx.notify())`: The button shows how many are open.
    pub(super) fn ensure_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ws), Some(area)) = (&self.workspace, &self.terminals) else {
            return;
        };
        let (ws, area, dirs) = (ws.clone(), area.clone(), self.dirs.clone());
        if self.side_panels.sidebar_root.as_deref() != Some(ws.root()) {
            self.side_panels.sidebar_root = Some(ws.root().to_path_buf());
            self.sidebar = None;
            let (ws, area, dirs) = (ws.clone(), area.clone(), dirs.clone());
            let visible = !self.diff_state.collapsed;
            let diff = {
                let (ws, area, dirs) = (ws.clone(), area.clone(), dirs.clone());
                cx.new(|cx| DiffSidebar::new(ws, dirs, area, visible, cx))
            };
            self.side_panels.diff_sub = Some(cx.observe(&diff, |_, _, cx| cx.notify()));
            self.diff_panel = Some(diff);
            let todo = {
                let (ws, area) = (ws.clone(), area.clone());
                cx.new(|cx| TodoPanel::new(ws, area, window, cx))
            };
            todo.update(cx, |p, cx| p.set_visible(self.todo_open, cx));
            self.side_panels.todo_subs = Some([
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
            self.side_panels.ghosts_subs = Some([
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
            let plan = {
                let area = area.clone();
                cx.new(|cx| PlanPanel::new(area, cx))
            };
            self.side_panels.plan_sub = Some(cx.subscribe_in(
                &plan,
                window,
                |this, _, _: &ClosePlan, window, cx| this.set_plan_open(false, window, cx),
            ));
            self.plan_panel = Some(plan);
        }
        if let Some(todo) = &self.todo_panel {
            let side = self.panel_sides().todo;
            todo.update(cx, |p, cx| p.set_side(side, cx));
        }
        if let Some(ghosts) = &self.ghosts_panel {
            let side = self.panel_sides().ghosts;
            ghosts.update(cx, |p, cx| p.set_side(side, cx));
        }
        if let Some(plan) = &self.plan_panel {
            let side = self.panel_sides().plan;
            plan.update(cx, |p, cx| p.set_side(side, cx));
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
    pub fn plan_panel(&self) -> Option<&Entity<PlanPanel>> {
        self.plan_panel.as_ref()
    }

    pub fn set_plan_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open {
            self.bump(Panel::Plan, cx);
        }
        if self.plan_open != open {
            let present = self.plan_panel.is_some();
            if present {
                self.reshare(Panel::Plan, open);
            }
            self.plan_open = open;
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
    pub(super) fn focus_sidebar(&mut self, target: FocusTarget, cx: &mut Context<Self>) {
        if self.screen != ScreenKind::Main
            || !self.settings.tickets_enabled
            || self.settings_full_page(cx)
        {
            return;
        }
        self.set_sidebar_collapsed(false, cx);
        if let Some(s) = &self.sidebar {
            s.update(cx, |s, cx| s.request_focus(target, cx));
        }
    }
}
