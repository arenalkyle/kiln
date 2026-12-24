//! Starting terminals: shells, Sessions, new tabs and splits.

use super::*;

impl TerminalArea {
    pub(super) fn spawn_terminal(
        &mut self,
        spec: &TabSpec,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        if let Some(path) = &spec.doc {
            let id = TerminalId(DOC_TAB_BASE + self.next_doc);
            self.next_doc += 1;
            let view = cx.new(|cx| DocView::new(path, cx));
            cx.subscribe(&view, |this, _, ev: &OpenPath, cx| this.open_at(ev, cx))
                .detach();
            cx.subscribe(&view, |this, _, ev: &OpenSource, cx| {
                this.open_source(&ev.0, cx)
            })
            .detach();
            let sub = cx.subscribe(&view, move |this, _, ev: &FileEvent, cx| {
                this.file_event(id, ev, cx)
            });
            self.docs.insert(id, view);
            self.subs.insert(id, sub);
            return Some(id);
        }
        if let Some(target) = &spec.diff {
            let id = TerminalId(DOC_TAB_BASE + self.next_doc);
            self.next_doc += 1;
            let ws = self.context.as_ref().map(|(ws, _)| ws.clone());
            let (dirs, area) = (self.dirs.clone(), cx.entity().downgrade());
            let target = target.clone();
            self.diffs
                .insert(id, cx.new(|cx| DiffView::new(target, ws, dirs, area, cx)));
            return Some(id);
        }
        if let Some(path) = &spec.file {
            let id = TerminalId(DOC_TAB_BASE + self.next_doc);
            self.next_doc += 1;
            let dirs = self.dirs.clone();
            let view = cx.new(|cx| FileView::new(path, dirs, cx));
            let sub = cx.subscribe(&view, move |this, _, ev: &FileEvent, cx| {
                this.file_event(id, ev, cx)
            });
            self.files.insert(id, view);
            self.subs.insert(id, sub);
            return Some(id);
        }
        let sp = SpawnSpec {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: spec.cwd.clone().or_else(|| Some(self.cwd.clone())),
            env: Vec::new(),
            env_remove: Vec::new(),
            size: GridSize::DEFAULT,
        };
        match self.spawn_spec(sp, cx) {
            Ok(id) => Some(id),
            Err(e) => {
                self.notice = Some(format!("Could not start a terminal: {e}"));
                None
            }
        }
    }

    fn spawn_spec(
        &mut self,
        mut sp: SpawnSpec,
        cx: &mut Context<Self>,
    ) -> Result<TerminalId, String> {
        if let Some((_, settings)) = &self.context {
            sp.env
                .extend(settings.terminal_env(|k| std::env::var_os(k).is_some()));
        }
        #[cfg(test)]
        crate::e2e::neutral_spawn(&mut sp);
        let id = self.service.spawn(sp).map_err(|e| e.to_string())?;
        let handle = self.service.get(id).ok_or("terminal vanished")?;
        let view = self.terminal_view_of(handle, cx);
        let sub = cx.subscribe(&view, move |this, _, _: &TerminalChanged, cx| {
            this.terminal_signals(id, cx);
            this.stop_browser_of_ended(id, cx);
            cx.notify();
        });
        cx.subscribe(&view, |this, _, ev: &OpenPath, cx| this.open_at(ev, cx))
            .detach();
        self.views.insert(id, view);
        self.subs.insert(id, sub);
        self.numbers.assign(id);
        Ok(id)
    }

    /// A new view of a terminal, its notices shown in the notice line.
    pub(super) fn terminal_view_of(
        &self,
        handle: TerminalHandle,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let pasted = self.dirs.pasted_dir();
        let view = cx.new(|cx| TerminalView::new(handle, pasted, cx));
        cx.subscribe(&view, |this, _, notice: &TerminalNotice, cx| {
            this.set_notice(notice.0.clone(), cx);
        })
        .detach();
        view
    }

    pub fn new_tab(&mut self, window: WindowId, cx: &mut Context<Self>) {
        let spec = self.default_spec();
        self.open_tab(window, spec, cx);
    }

    /// Sessions being started right now.
    pub fn starting(&self) -> usize {
        self.starting
    }

    /// Starts a Session from the bar in `window`: in `folder`, else in the focused terminal's
    /// current folder, else in the Workspace root. Finding that folder reads the process list,
    /// off the UI thread.
    ///
    /// At `if launch == Launch::Claude && …`: A second click while the first is still starting is
    /// the same request.
    pub fn start(
        &mut self,
        window: WindowId,
        launch: Launch,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if launch == Launch::Claude && std::mem::replace(&mut self.claude_starting, true) {
            return;
        }
        self.starting += 1;
        cx.notify();
        let run = move |a: &mut Self, folder: PathBuf, acx: &mut Context<Self>| {
            a.starting -= 1;
            match launch {
                Launch::Shell => {
                    let spec = TabSpec {
                        cwd: Some(folder),
                        ..a.default_spec()
                    };
                    a.open_tab(window, spec, acx);
                }
                Launch::Claude => {
                    let result = a.context.clone().ok_or("no Workspace is open".to_owned());
                    let result = result.and_then(|(_, settings)| {
                        let shell = Some(new_shell());
                        let binding = Binding::Scratch;
                        a.launch_session(window, &settings, binding, folder, shell, acx)
                    });
                    if let Err(e) = result {
                        a.claude_starting = false;
                        a.set_notice(format!("Could not start Claude: {e}"), acx);
                    }
                }
            }
            acx.notify();
        };
        match folder {
            Some(folder) => run(self, folder, cx),
            None => self.in_current_folder(window, cx, run),
        }
    }

    /// Starts a terminal from `spec` as a new tab in `window`'s focused pane.
    pub fn open_tab(
        &mut self,
        window: WindowId,
        spec: TabSpec,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let window = self.open_window_or_main(window);
        let terminal = self.spawn_terminal(&spec, cx)?;
        if !self.windows.add_tab(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return None;
        }
        self.windows.set_focused(window);
        self.after_change(cx);
        Some(terminal)
    }

    /// Starts a Session with the app's Settings: the agent command in a new tab of `window`.
    ///
    /// At `let (cwd, shell) = (self.cwd.clone(), …`: Typed into a shell, as from the bar: the
    /// terminal is still usable when Claude exits.
    pub fn start_session(
        &mut self,
        window: WindowId,
        binding: Binding,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        if let Some((_, id)) = self.starting_for.iter().find(|(b, _)| *b == binding) {
            return Ok(id.clone());
        }
        let (_, settings) = self.context.clone().ok_or("no Workspace is open")?;
        let (cwd, shell) = (self.cwd.clone(), Some(new_shell()));
        let id = self.launch_session(window, &settings, binding.clone(), cwd, shell, cx)?;
        self.starting_for.push((binding, id.clone()));
        Ok(id)
    }

    /// Like [`TerminalArea::start_session`] with explicit Settings (`--smoke` swaps the agent).
    /// The ID is returned at once; the slow part (the start snapshot, `git`) runs off the UI
    /// thread and the tab opens when it is done, before the agent exists. Failures show as a
    /// notice.
    pub fn start_session_with(
        &mut self,
        window: WindowId,
        settings: &Settings,
        binding: Binding,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        self.launch_session(window, settings, binding, self.cwd.clone(), None, cx)
    }

    /// Starts a Session in `cwd`; with a `shell`, the agent command is typed into it.
    fn launch_session(
        &mut self,
        window: WindowId,
        settings: &Settings,
        binding: Binding,
        cwd: PathBuf,
        shell: Option<ShellSpec>,
        cx: &mut Context<Self>,
    ) -> Result<SessionId, String> {
        let (ws, _) = self.context.clone().ok_or("no Workspace is open")?;
        let hook = default_hook_path().map_err(|e| e.to_string())?;
        let id = SessionId::generate();
        let (dirs, settings) = (self.dirs.clone(), settings.clone());
        let session_id = id.clone();
        let from_bar = shell.is_some() && binding == Binding::Scratch;
        let started = id.clone();
        self.starting += 1;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let opts = StartOptions {
                        id: Some(session_id),
                        shell,
                        ..StartOptions::default()
                    };
                    prepare_session_opts(&ws, &dirs, &settings, &hook, binding, &cwd, &opts)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |a, acx| {
                a.starting -= 1;
                a.starting_for.retain(|(_, id)| *id != started);
                if from_bar {
                    a.claude_starting = false;
                }
                acx.notify();
                let result = prepared.and_then(|p| {
                    a.open_session_tab(window, &p, acx)
                        .inspect_err(|e| p.failed(e))
                        .map(|_| {
                            if let Some(e) = &p.browser_error {
                                a.set_notice(format!("Session started without {e}"), acx);
                            } else if let Some(e) = &p.kit_problem {
                                a.set_notice(e.clone(), acx);
                            } else if p.browser.as_ref().is_some_and(|b| b.headed()) {
                                a.set_notice(
                                    "No headless browser; this Session's has a window".into(),
                                    acx,
                                );
                            }
                        })
                });
                if let Err(e) = result {
                    a.set_notice(format!("Could not start a Session: {e}"), acx);
                }
            });
        })
        .detach();
        Ok(id)
    }

    fn open_session_tab(
        &mut self,
        window: WindowId,
        prepared: &PreparedSession,
        cx: &mut Context<Self>,
    ) -> Result<TerminalId, String> {
        let window = self.open_window_or_main(window);
        let (terminal, spec) = self.spawn_session(prepared, cx)?;
        if !self.windows.add_tab(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return Err("could not add the tab".into());
        }
        self.windows.set_focused(window);
        self.after_change(cx);
        Ok(terminal)
    }

    /// The terminal of a Session, not yet in any window.
    pub(super) fn spawn_session(
        &mut self,
        prepared: &PreparedSession,
        cx: &mut Context<Self>,
    ) -> Result<(TerminalId, TabSpec), String> {
        let terminal = self.spawn_spec(prepared.spawn.clone(), cx)?;
        let spec = TabSpec {
            title: prepared.title.clone(),
            program: None,
            args: Vec::new(),
            cwd: prepared.spawn.cwd.clone(),
            doc: None,
            diff: None,
            file: None,
        };
        self.session_labels.insert(terminal, prepared.title.clone());
        self.restore.agents.insert(
            terminal,
            (prepared.id.to_string(), prepared.binding.clone()),
        );
        if let Some(handle) = self.service.get(terminal) {
            prepared.attached(&handle);
        }
        if let Some(browser) = &prepared.browser {
            let watch = self.watch_pages(terminal, browser.cdp_endpoint(), cx);
            let capture = self.context.as_ref().map(|(_, s)| {
                let (session, days) = (prepared.id.to_string(), s.snapshot_prune_days());
                let end = browser.cdp_endpoint();
                crate::page_shots_view::capture(end, &self.dirs, &session, days, cx)
            });
            let link = BrowserLink {
                endpoint: browser.cdp_endpoint(),
                browser: Some(Arc::downgrade(browser)),
                headed: browser.headed(),
                content: false,
                _watch: Some(watch),
                _capture: capture,
            };
            self.browsers.insert(terminal, link);
        }
        Ok((terminal, spec))
    }

    /// Splits the focused pane with a new shell, started like any other: in the focused
    /// terminal's folder.
    ///
    /// At `if layout.terminal_ids().is_empty()`: Nothing to split yet: the new shell fills the
    /// empty pane.
    ///
    /// At `let pane = if l.pane(pane).is_some()`: The pane may have closed while the folder was
    /// looked up.
    pub fn split(&mut self, window: WindowId, axis: Axis, cx: &mut Context<Self>) {
        let Some(layout) = self.windows.layout(window) else {
            return;
        };
        if layout.terminal_ids().is_empty() {
            return self.new_tab(window, cx);
        }
        let pane = layout.focus();
        self.in_current_folder(window, cx, move |a, folder, cx| {
            let spec = TabSpec {
                cwd: Some(folder),
                ..a.default_spec()
            };
            let Some(terminal) = a.spawn_terminal(&spec, cx) else {
                return;
            };
            let tab = Tab { terminal, spec };
            let split = a.windows.layout_mut(window).and_then(|l| {
                let pane = if l.pane(pane).is_some() {
                    pane
                } else {
                    l.focus()
                };
                l.split(pane, axis, tab)
            });
            if split.is_none() {
                a.forget_terminal(terminal);
            }
            a.windows.set_focused(window);
            a.after_change(cx);
        });
    }

    /// Runs `then` with the folder a new terminal of `window` starts in: the focused terminal's
    /// current folder, else the Workspace root. Finding it reads the process list, off the UI
    /// thread.
    fn in_current_folder(
        &mut self,
        window: WindowId,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        let focused = self
            .active_terminal(window)
            .and_then(|t| self.service.get(t));
        let root = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let folder = cx
                .background_executor()
                .spawn(async move { start_folder(focused.and_then(|t| t.current_folder()), &root) })
                .await;
            let _ = this.update(cx, |a, acx| then(a, folder, acx));
        })
        .detach();
    }
}
