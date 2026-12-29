//! File, diff and document tabs.

use super::*;

/// True when `path` is `root` or lies under it (case-insensitive on Windows, either separator).
pub fn path_inside(path: &Path, root: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    let (p, r) = (norm(path), norm(root));
    let r = r.trim_end_matches('/');
    p == r || p.strip_prefix(r).is_some_and(|rest| rest.starts_with('/'))
}

/// Terminal IDs at or above this number belong to document tabs, which have no terminal.
pub(super) const DOC_TAB_BASE: u64 = 1 << 48;

#[derive(Default)]
pub(super) struct State {
    /// Remembered Working Doc tabs not reopened because Tickets are off.
    pub(super) held_tabs: Vec<TabSpec>,
}

impl TerminalArea {
    pub fn doc_view(&self, id: TerminalId) -> Option<&Entity<DocView>> {
        self.docs.get(&id)
    }

    pub fn diff_view(&self, id: TerminalId) -> Option<&Entity<DiffView>> {
        self.diffs.get(&id)
    }

    /// Shows one file's diff in a tab of the focused window, or selects the tab that already
    /// shows it.
    pub fn open_diff_tab(
        &mut self,
        target: DiffTarget,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let existing = self.windows.terminal_ids().into_iter().find(|id| {
            self.windows
                .tab(*id)
                .is_some_and(|t| t.spec.diff.as_ref() == Some(&target))
        });
        if let Some(id) = existing {
            self.activate(id, cx);
            return Some(id);
        }
        let window = self.windows.focused();
        self.open_tab(window, TabSpec::diff_tab(target), cx)
    }

    pub fn graph_view(&self, id: TerminalId) -> Option<&Entity<GraphView>> {
        self.graphs.get(&id)
    }

    /// Shows a Ticket's graph in a tab of the focused window, or selects the tab that already
    /// shows it.
    pub fn open_graph_tab(&mut self, ticket: &str, cx: &mut Context<Self>) -> Option<TerminalId> {
        let existing = self.windows.terminal_ids().into_iter().find(|id| {
            self.windows
                .tab(*id)
                .is_some_and(|t| t.spec.graph.as_deref() == Some(ticket))
        });
        if let Some(id) = existing {
            self.activate(id, cx);
            return Some(id);
        }
        self.file_state
            .held_tabs
            .retain(|t| t.graph.as_deref() != Some(ticket));
        let window = self.windows.focused();
        let id = self.open_tab(window, TabSpec::graph_tab(ticket), cx)?;
        self.focus_active(cx);
        Some(id)
    }

    pub fn file_view(&self, id: TerminalId) -> Option<&Entity<FileView>> {
        self.files.get(&id)
    }

    /// Shows a text file in a File tab, or selects the tab that already shows it. It never
    /// covers a terminal: see [`Layout::open_beside`].
    ///
    /// At `.is_some_and(|f| path_inside(f, path) && …`: Inside each other: the same file, however
    /// it is spelled.
    pub fn open_file(&mut self, path: &Path, cx: &mut Context<Self>) -> Result<(), String> {
        let existing = self.windows.terminal_ids().into_iter().find(|id| {
            self.windows
                .tab(*id)
                .and_then(|t| t.spec.file.as_deref())
                .is_some_and(|f| path_inside(f, path) && path_inside(path, f))
        });
        if let Some(id) = existing {
            self.activate(id, cx);
            self.raise_window_of(id, cx);
            return Ok(());
        }
        if !path.is_file() {
            return Err(format!("{} no longer exists", path.display()));
        }
        let failed = || format!("could not open a tab for {}", path.display());
        let window = self.windows.focused();
        let spec = TabSpec::file_tab(path);
        let terminal = self.spawn_terminal(&spec, cx).ok_or_else(failed)?;
        if !self.open_beside(window, Tab { terminal, spec }) {
            self.forget_terminal(terminal);
            return Err(failed());
        }
        self.after_change(cx);
        Ok(())
    }

    /// At `let share = l.maximised().and_then(|m|`: A maximised pane splits at the size it goes
    /// back to.
    pub(super) fn open_beside(&mut self, window: WindowId, tab: Tab) -> bool {
        let width = self.windows.layout(window).and_then(|l| {
            let bounds = self.pane_bounds.borrow();
            let width = bounds.get(&(window, l.focus()))?.size.width.as_f32();
            let share = l.maximised().and_then(|m| {
                l.rects()
                    .into_iter()
                    .find(|(p, _)| *p == m)
                    .map(|(_, r)| r.w)
            });
            Some(width * share.unwrap_or(1.0))
        });
        self.windows.set_focused(window);
        self.windows
            .layout_mut(window)
            .is_some_and(|l| l.open_beside(tab, width))
    }

    /// Moves a viewer tab that a terminal covers (dragged or restored into its pane) to where a
    /// new one would open.
    ///
    /// At `self.windows.close_tab(id);`: The pane keeps its terminal, so neither it nor its window
    /// goes away.
    pub(super) fn uncover(&mut self, id: TerminalId) {
        let Some(window) = self.windows.window_of(id) else {
            return;
        };
        let covered = self
            .windows
            .layout(window)
            .is_some_and(|l| l.is_behind_terminal(id));
        if let Some(tab) = self.windows.tab(id).filter(|_| covered).cloned() {
            self.windows.close_tab(id);
            self.open_beside(window, tab);
        }
    }

    /// [`open_file`](Self::open_file) at the line a path or link named; failures are shown in
    /// a pop-up.
    pub fn open_at(&mut self, target: &OpenPath, cx: &mut Context<Self>) {
        if let Err(e) = self.open_file(&target.path, cx) {
            self.set_error(e, cx);
            cx.notify();
            return;
        }
        let view = self.focused_tab().and_then(|t| self.files.get(&t.terminal));
        if let (Some(view), Some(line)) = (view.cloned(), target.line) {
            view.update(cx, |v, cx| v.goto(line, target.column.unwrap_or(1), cx));
        }
    }

    /// [`open_file`](Self::open_file) showing the source: a new tab starts in Raw, one that
    /// is open keeps its mode and cursor.
    pub fn open_source(&mut self, path: &Path, cx: &mut Context<Self>) {
        let open: Vec<TerminalId> = self.files.keys().copied().collect();
        if let Err(e) = self.open_file(path, cx) {
            self.set_error(e, cx);
            cx.notify();
            return;
        }
        if let Some(tab) = self.focused_tab().map(|t| t.terminal)
            && !open.contains(&tab)
            && let Some(view) = self.files.get(&tab).cloned()
        {
            view.update(cx, |v, cx| v.set_formatted(false, cx));
        }
    }

    /// A clicked notification: its terminal, in front, or the main window for one without a
    /// terminal. Nothing when the terminal was closed meanwhile.
    ///
    /// At `if self.hidden`: A click on any notification brings a closed window back.
    pub(super) fn open_clicked(&mut self, id: Option<TerminalId>, cx: &mut Context<Self>) {
        if self.hidden {
            cx.defer(|cx| crate::background::show(cx).detach());
        }
        let Some(id) = id else {
            self.raise_window(Some(MAIN_WINDOW), cx);
            return;
        };
        if let Some(window) = self.windows.window_of(id) {
            self.show_numbered(window, id, cx);
        }
    }

    fn ticket_path(&self, ws: &Workspace, id: &str) -> Result<PathBuf, String> {
        let direct = ws.tickets_dir().join(format!("{id}.md"));
        if direct.is_file() {
            return Ok(direct);
        }
        let mut index = Index::open(ws, &self.dirs).map_err(|e| e.to_string())?;
        index.sync().map_err(|e| e.to_string())?;
        Ok(index.resolve(id).map_err(|e| e.to_string())?.path)
    }

    /// Opens the Working Doc: markdown in a doc tab beside the terminals, HTML in the webview
    /// helper, a link in the system browser. With `create`, a missing doc is created first.
    pub fn open_working_doc(
        &mut self,
        window: WindowId,
        target: &DocTarget,
        create: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (ws, _) = self.context.clone().ok_or("no Workspace is open")?;
        let (title, doc) = match target {
            DocTarget::Ticket(id) => {
                let ticket =
                    Ticket::read(&self.ticket_path(&ws, id)?).map_err(|e| e.to_string())?;
                let found = workdoc::resolve_for_ticket(&ws, &ticket).filter(|d| match d {
                    WorkingDoc::File { path, .. } => path.is_file(),
                    WorkingDoc::Url(_) => true,
                });
                let doc = match found {
                    Some(d) => d,
                    None if create => {
                        workdoc::create_for_ticket(&ws, &ticket).map_err(|e| e.to_string())?
                    }
                    None => return Err(format!("{id} has no Working Doc yet")),
                };
                (format!("{id} doc"), doc)
            }
            DocTarget::External(id) => {
                let doc = match workdoc::resolve_for_external(&ws, id) {
                    Some(d) => d,
                    None if create => {
                        let title = workdoc::stub_title(&ws, id);
                        workdoc::create_for_external(&ws, id, title.as_deref())
                            .map_err(|e| e.to_string())?
                    }
                    None => return Err(format!("{id} has no Working Doc yet")),
                };
                (format!("{id} doc"), doc)
            }
        };
        match doc {
            WorkingDoc::Url(url) => {
                cx.open_url(&url);
                Ok(())
            }
            WorkingDoc::File {
                path,
                kind: DocKind::Html,
            } => crate::webview::open(&path),
            WorkingDoc::File { path, .. } => {
                self.open_doc_tab(window, &path, &title, cx);
                Ok(())
            }
        }
    }

    /// Opens the stub of an External ticket in the default editor, creating it first when it
    /// is missing.
    pub fn open_external_stub(&mut self, id: &str, url: &str) -> Result<(), String> {
        let (ws, _) = self.context.as_ref().ok_or("no Workspace is open")?;
        ensure_external_stub(ws, id, url).map_err(|e| e.to_string())?;
        let path = kiln_core::ticket::external_path(ws, id).map_err(|e| e.to_string())?;
        crate::sidebar::open_in_default_app(&path)
    }

    /// Shows a markdown file in a doc tab of `window`, or selects the tab that already shows it.
    ///
    /// At `self.file_state.held_tabs.retain(|t| t.doc.as_deref() != …`: Open again: from now on it is
    /// remembered as an open tab, and closing it forgets it.
    pub fn open_doc_tab(
        &mut self,
        window: WindowId,
        path: &Path,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Option<TerminalId> {
        let existing = self.windows.terminal_ids().into_iter().find(|id| {
            self.windows
                .tab(*id)
                .is_some_and(|t| t.spec.doc.as_deref() == Some(path))
        });
        if let Some(id) = existing {
            self.activate(id, cx);
            return Some(id);
        }
        self.file_state
            .held_tabs
            .retain(|t| t.doc.as_deref() != Some(path));
        let spec = TabSpec::document(path, title);
        self.open_tab(window, spec, cx)
    }

    pub(super) fn file_event(&mut self, id: TerminalId, ev: &FileEvent, cx: &mut Context<Self>) {
        match ev {
            FileEvent::DirtyChanged(dirty) => {
                if *dirty {
                    self.unsaved.insert(id);
                } else {
                    self.unsaved.remove(&id);
                }
                cx.notify();
            }
            FileEvent::Close => self.close_tab(id, cx),
            FileEvent::Open(target) => self.open_at(target, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_inside_compares_whole_components() {
        let root = Path::new("/ws/notes");
        assert!(path_inside(Path::new("/ws/notes/a.md"), root));
        assert!(path_inside(Path::new("/ws/notes"), root));
        assert!(!path_inside(Path::new("/ws/notes2/a.md"), root));
        assert!(!path_inside(Path::new("/ws"), root));
        assert!(path_inside(Path::new(r"/ws\notes\sub\a.md"), root));
    }
}
