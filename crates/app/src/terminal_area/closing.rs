//! Closing tabs and panes, unsaved edits and forgetting a terminal.

use super::*;

impl TerminalArea {
    /// Selects the tab `id` and asks what to do with its unsaved changes.
    fn ask_unsaved(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some(view) = self.files.get(&id).cloned() {
            self.activate(id, cx);
            self.raise_window_of(id, cx);
            view.update(cx, |v, cx| v.ask_close(cx));
        } else if let Some(view) = self.docs.get(&id).cloned() {
            self.activate(id, cx);
            self.raise_window_of(id, cx);
            view.update(cx, |v, cx| v.ask_close(cx));
        }
    }

    /// The app is quitting without having asked (the OS ended it): keeps a recovery copy of
    /// each unsaved edit. The edited files themselves are not written.
    pub(super) fn keep_unsaved(&self, cx: &App) {
        for id in &self.unsaved {
            let file = self.files.get(id).and_then(|v| {
                let v = v.read(cx);
                Some((v.path(), v.unsaved_text(cx)?))
            });
            let unsaved = file.or_else(|| {
                let v = self.docs.get(id)?.read(cx);
                Some((v.path(), v.unsaved_text(cx)?))
            });
            if let Some((path, text)) = unsaved
                && let Err(e) = recovery::save(&self.dirs, path, &text)
            {
                eprintln!("kiln: could not keep the unsaved {}: {e}", path.display());
            }
        }
    }

    /// Tests only: the header poll has not seen the terminal's command yet.
    #[cfg(test)]
    pub(crate) fn forget_child(&mut self, id: TerminalId) {
        self.headers_epoch += 1;
        if let Some(header) = self.headers.get_mut(&id) {
            header.child = false;
        }
    }

    /// Whether a tab of the main window is asking what to do with its unsaved changes.
    pub(crate) fn asking_unsaved_in_main(&self, cx: &App) -> bool {
        let Some(layout) = self.windows.layout(MAIN_WINDOW) else {
            return false;
        };
        layout
            .panes()
            .into_iter()
            .filter_map(kiln_core::layout::Pane::active_tab)
            .any(|tab| {
                let id = tab.terminal;
                self.files
                    .get(&id)
                    .is_some_and(|v| v.read(cx).prompt().is_some())
                    || self.docs.get(&id).is_some_and(|v| v.read(cx).asking())
            })
    }

    /// Asks each unsaved tab what to do; false when there is none.
    pub(crate) fn ask_all_unsaved(&mut self, cx: &mut Context<Self>) -> bool {
        let unsaved: Vec<TerminalId> = self.unsaved.iter().copied().collect();
        for id in &unsaved {
            self.ask_unsaved(*id, cx);
        }
        !unsaved.is_empty()
    }

    /// Whether the app may quit. With unsaved File or document tabs it may not: each of them
    /// asks. Then, with work running, the main window asks. With shells to look at first it
    /// says no, and quits by itself when they have nothing running.
    pub fn confirm_quit(&mut self, cx: &mut Context<Self>) -> bool {
        !self.ask_all_unsaved(cx) && !self.ask_close_running(Target::Quit, cx)
    }

    pub(super) fn forget_terminal(&mut self, id: TerminalId) {
        self.session_labels.remove(&id);
        self.terminal_accounts.remove(&id);
        self.restore.agents.remove(&id);
        self.restore.background.remove(&id);
        self.notifications.forget(id);
        self.idle.forget(id);
        if let Some(name) = self.ended_name(id) {
            self.running.terminal_closed(id, name);
        }
        self.numbers.remove(id);
        self.headers.remove(&id);
        self.docs.remove(&id);
        self.diffs.remove(&id);
        self.graphs.remove(&id);
        self.files.remove(&id);
        self.unsaved.remove(&id);
        self.views.remove(&id);
        self.subs.remove(&id);
        self.browsers.remove(&id);
        self.browser_panels.remove(&id);
        self.service.close(id);
    }

    /// Closes a tab; a File tab with unsaved changes, and a terminal that still works, ask
    /// first.
    pub fn close_tab(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if self.unsaved.contains(&id) {
            self.ask_unsaved(id, cx);
            return;
        }
        if !self.ask_close_running(Target::Tab(id), cx) {
            self.close_tab_now(id, cx);
        }
    }

    pub(crate) fn close_tab_now(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if self.windows.close_tab(id) {
            self.forget_terminal(id);
            self.after_change(cx);
        }
    }

    pub fn close_active_tab(&mut self, window: WindowId, cx: &mut Context<Self>) {
        if let Some(id) = self.active_terminal(window) {
            self.close_tab(id, cx);
        }
    }

    pub fn close_pane(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let Some(pane) = self.windows.layout(window).map(Layout::focus) else {
            return;
        };
        if !self.ask_unsaved_in(window, pane, cx)
            && !self.ask_close_running(Target::Pane(window, pane), cx)
        {
            self.close_pane_now(window, pane, cx);
        }
    }

    /// Asks about the first unsaved tab of `pane`; false when it has none.
    pub(crate) fn ask_unsaved_in(
        &mut self,
        window: WindowId,
        pane: PaneId,
        cx: &mut Context<Self>,
    ) -> bool {
        let unsaved = self.windows.layout(window).and_then(|l| {
            l.pane(pane)?
                .tabs
                .iter()
                .map(|t| t.terminal)
                .find(|t| self.unsaved.contains(t))
        });
        if let Some(id) = unsaved {
            self.ask_unsaved(id, cx);
        }
        unsaved.is_some()
    }

    pub(crate) fn close_pane_now(
        &mut self,
        window: WindowId,
        pane: PaneId,
        cx: &mut Context<Self>,
    ) {
        for id in self.windows.close_pane(window, pane) {
            self.forget_terminal(id);
        }
        self.after_change(cx);
    }

    /// Closes every terminal and detached window; leaves one empty main pane.
    pub fn close_all(&mut self, cx: &mut Context<Self>) {
        for id in self.windows.clear() {
            self.forget_terminal(id);
        }
        self.after_change(cx);
    }
}
