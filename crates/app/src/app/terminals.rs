use gpui::{Context, Entity, Subscription, Window, prelude::*};
use kiln_core::windows::MAIN_WINDOW;

use super::AppView;
use crate::background;
use crate::cards_model::PanelTarget;
use crate::panel_sides::Panel;
use crate::restore_bar::RestoreBar;
use crate::session_bar::SessionBar;
use crate::terminal_area::{AreaEvent, TerminalArea};
use crate::terminal_window::TerminalWindow;

#[derive(Default)]
pub(super) struct State {
    pub(super) panel_sub: Option<Subscription>,
    pub(super) area_sub: Option<Subscription>,
}

impl AppView {
    /// Creates the terminal area once a Workspace is open; terminals outlive screen switches.
    pub(super) fn ensure_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn attach_terminals(
        &mut self,
        area: Entity<TerminalArea>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main = {
            let area = area.clone();
            cx.new(|cx| TerminalWindow::new(area, MAIN_WINDOW, window, cx))
        };
        self.terminal_subs.area_sub =
            Some(cx.subscribe_in(&area, window, |this, _, ev, window, cx| {
                this.on_area_event(ev, window, cx);
            }));
        let panel = main.read(cx).cards_panel().clone();
        self.terminal_subs.panel_sub = Some(cx.observe(&panel, |_, _, cx| cx.notify()));
        self.restore_bar = Some(cx.new(|cx| RestoreBar::new(area.clone(), cx)));
        self.terminals = Some(area);
        self.main_terminals = Some(main);
        let area = self.terminals.clone();
        self.session_bar =
            area.map(|a| cx.new(|cx| SessionBar::new(a, MAIN_WINDOW, panel.clone(), window, cx)));
    }

    /// At `if matches!(ev, AreaEvent::OpenTicket(_)) && …`: A header chip's "Open ticket"
    /// shows the sidebar (the sidebar opens the detail).
    fn on_area_event(&mut self, ev: &AreaEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let AreaEvent::StatusBarText(size) = *ev {
            self.area_status_text(size, window, cx);
        }
        if matches!(ev, AreaEvent::OpenTicket(_)) && self.settings.tickets_enabled {
            self.set_sidebar_collapsed(false, cx);
        }
        if matches!(ev, AreaEvent::AskingToQuit) {
            self.asked_to_quit(cx);
        }
        if matches!(ev, AreaEvent::ShowDiff) {
            self.set_diff_panel_collapsed(false, cx);
        }
        if matches!(ev, AreaEvent::TogglePlan) {
            let open = !self.shown(Panel::Plan);
            self.set_plan_open(open, window, cx);
        }
        if let AreaEvent::HideWarnings(choice) = ev {
            let choice = choice.clone();
            self.change_settings(|s| choice.add_to(&mut s.hidden_warnings), window, cx);
        }
        if let AreaEvent::BarChoice(entry) = ev {
            self.choose_bar_entry(entry.clone(), window, cx);
        }
        if let AreaEvent::Folders(change) = ev {
            self.save_folders(change.clone(), cx);
        }
        if matches!(ev, AreaEvent::AddAccount) {
            self.ask_for_account(window, cx);
        }
        if let AreaEvent::FirstAccountBack(why) = ev {
            self.first_account_back(why, cx);
        }
        self.show_card_event(ev, cx);
    }

    /// At `cx.defer(|cx| background::show(cx).detach());`: Asked from a detached window, the
    /// question is behind it.
    fn asked_to_quit(&mut self, cx: &mut Context<Self>) {
        self.show_main(cx);
        cx.defer(|cx| background::show(cx).detach());
    }

    fn show_card_event(&mut self, ev: &AreaEvent, cx: &mut Context<Self>) {
        let panel = self.main_terminals.as_ref();
        let panel = panel.map(|main| main.read(cx).cards_panel().clone());
        match (ev, panel) {
            (AreaEvent::ShowCard(id), Some(panel)) => {
                panel.update(cx, |p, cx| p.show_card(id.clone(), cx));
            }
            (AreaEvent::ShowInbox, Some(panel)) => {
                panel.update(cx, |p, cx| p.show(PanelTarget::Inbox, None, cx));
            }
            (AreaEvent::ShowSessionCard(session), Some(panel)) => {
                panel.update(cx, |p, cx| p.show_asked(session.clone(), cx));
            }
            _ => {}
        }
    }
}
