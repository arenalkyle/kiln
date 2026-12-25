//! The browser panels beside terminals.

use super::*;

/// The browser of a Session tab.
pub(super) struct BrowserLink {
    pub(super) endpoint: Endpoint,
    /// `None` for `--smoke`'s fake browser.
    pub(super) browser: Option<Weak<Browser>>,
    pub(super) headed: bool,
    /// A page with content is open; until then there is no button.
    pub(super) content: bool,
    /// Follows the pages; dropped with the link.
    pub(super) _watch: Option<Task<()>>,
    /// Takes the pictures of the Session's pages (42.2); dropped with the link.
    pub(super) _capture: Option<Task<()>>,
}

impl BrowserLink {
    fn alive(&self) -> bool {
        self.browser
            .as_ref()
            .is_none_or(|b| b.upgrade().is_some_and(|b| b.is_running()))
    }
}

impl TerminalArea {
    /// Whether this tab has a Session browser with a page to show (or a panel to close).
    pub fn has_browser(&self, id: TerminalId) -> bool {
        self.browser_panels.contains_key(&id)
            || self
                .browsers
                .get(&id)
                .is_some_and(|l| l.content && l.alive())
    }

    /// Follows the pages of a tab's browser, for [`Self::has_browser`].
    ///
    /// At `let _ = this.update(cx, |a, cx|`: Connection lost: no button, but an open panel stays to
    /// say why.
    pub(super) fn watch_pages(
        &self,
        id: TerminalId,
        endpoint: Endpoint,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let watch = PageWatch::connect(endpoint);
        cx.spawn(async move |this, cx| {
            let changes = watch.changes();
            while let Ok(content) = changes.recv_async().await {
                if this
                    .update(cx, |a, cx| a.set_browser_content(id, content, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |a, cx| {
                if let Some(link) = a.browsers.get_mut(&id) {
                    link.content = false;
                    cx.notify();
                }
            });
        })
    }

    /// The last page with content closing takes the open panel with the button.
    fn set_browser_content(&mut self, id: TerminalId, content: bool, cx: &mut Context<Self>) {
        let Some(link) = self.browsers.get_mut(&id) else {
            return;
        };
        link.content = content;
        if !content && self.browser_panels.contains_key(&id) {
            self.toggle_browser_panel(id, cx);
        }
        cx.notify();
    }

    /// Tests only: a tab's browser at `endpoint`, followed like a real one.
    #[cfg(test)]
    pub fn test_watch_browser(
        &mut self,
        id: TerminalId,
        endpoint: Endpoint,
        cx: &mut Context<Self>,
    ) {
        let watch = self.watch_pages(id, endpoint.clone(), cx);
        let link = BrowserLink {
            endpoint,
            browser: None,
            headed: false,
            content: false,
            _watch: Some(watch),
            _capture: None,
        };
        self.browsers.insert(id, link);
    }

    pub fn browser_panel(&self, id: TerminalId) -> Option<&Entity<BrowserPanel>> {
        self.browser_panels.get(&id)
    }

    /// Opens or closes the screencast panel beside a Session's terminal.
    pub fn toggle_browser_panel(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if let Some(panel) = self.browser_panels.remove(&id) {
            panel.update(cx, BrowserPanel::stop);
            self.focus_active(cx);
        } else if let Some(link) = self.browsers.get(&id).filter(|l| l.alive()) {
            let (endpoint, headed) = (link.endpoint.clone(), link.headed);
            let panel = cx.new(|cx| BrowserPanel::new(endpoint, headed, cx));
            self.browser_panels.insert(id, panel);
        }
        cx.notify();
    }

    /// `--smoke` only: gives a tab a browser at `endpoint` (a fake one).
    ///
    /// At `content: true`: The fake serves one client, the panel: nothing watches its pages.
    pub fn smoke_link_browser(&mut self, id: TerminalId, endpoint: Endpoint) {
        let link = BrowserLink {
            endpoint,
            browser: None,
            headed: false,
            content: true,
            _watch: None,
            _capture: None,
        };
        self.browsers.insert(id, link);
    }

    /// How many page pictures were kept: a change means the cards read theirs again.
    pub fn page_shots_kept(&self) -> u64 {
        self.shots_kept
    }

    pub fn page_shot_kept(&mut self, cx: &mut Context<Self>) {
        self.shots_kept += 1;
        cx.notify();
    }

    pub(super) fn stop_browser_of_ended(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        if self
            .service
            .get(id)
            .is_some_and(|t| t.exit_status().is_some() || t.agent_phase() == AgentPhase::Exited)
        {
            self.browsers.remove(&id);
            if let Some(panel) = self.browser_panels.get(&id) {
                panel.update(cx, BrowserPanel::stop);
            }
        }
    }

    /// Pauses the screencasts of panels behind another tab or a maximised pane.
    pub(super) fn sync_browser_panels(&mut self, cx: &mut Context<Self>) {
        for (id, panel) in &self.browser_panels {
            let visible = self
                .windows
                .window_of(*id)
                .and_then(|w| self.windows.layout(w))
                .is_some_and(|l| {
                    l.panes()
                        .iter()
                        .any(|p| l.shows(p.id) && p.active_tab().is_some_and(|t| t.terminal == *id))
                });
            panel.update(cx, |p, _| p.set_visible(visible));
        }
    }
}
