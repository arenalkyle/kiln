//! Window/tab layout model. Holds terminals by handle only: moving a tab
//! between windows never touches the pty (PLAN: ptys live in core).

use std::collections::HashMap;

use crate::term::{TerminalHandle, TerminalId};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct WindowId(pub u64);

pub const MAIN_WINDOW: WindowId = WindowId(0);

#[derive(Debug, Clone)]
pub struct WindowTabs {
    pub id: WindowId,
    pub tabs: Vec<TerminalId>,
    pub active: Option<TerminalId>,
}

pub struct Workspace {
    terminals: HashMap<TerminalId, TerminalHandle>,
    windows: Vec<WindowTabs>,
    next_window: u64,
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

impl Workspace {
    pub fn new() -> Self {
        Self {
            terminals: HashMap::new(),
            windows: vec![WindowTabs {
                id: MAIN_WINDOW,
                tabs: vec![],
                active: None,
            }],
            next_window: 1,
        }
    }

    pub fn terminal(&self, id: TerminalId) -> Option<&TerminalHandle> {
        self.terminals.get(&id)
    }

    pub fn window(&self, id: WindowId) -> Option<&WindowTabs> {
        self.windows.iter().find(|w| w.id == id)
    }

    fn window_mut(&mut self, id: WindowId) -> Option<&mut WindowTabs> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    pub fn windows(&self) -> &[WindowTabs] {
        &self.windows
    }

    /// Which window currently shows this terminal.
    pub fn window_of(&self, t: TerminalId) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|w| w.tabs.contains(&t))
            .map(|w| w.id)
    }

    /// Registers a terminal and shows it as a tab in `window`.
    pub fn add_terminal(&mut self, window: WindowId, handle: TerminalHandle) -> TerminalId {
        let id = handle.id();
        self.terminals.insert(id, handle);
        if let Some(w) = self.window_mut(window) {
            w.tabs.push(id);
            w.active = Some(id);
        }
        id
    }

    pub fn select(&mut self, window: WindowId, t: TerminalId) {
        if let Some(w) = self.window_mut(window) {
            if w.tabs.contains(&t) {
                w.active = Some(t);
            }
        }
    }

    /// Moves the tab into a brand-new window.
    pub fn detach(&mut self, t: TerminalId) -> Option<WindowId> {
        let from = self.window_of(t)?;
        if from != MAIN_WINDOW {
            return None; // already detached
        }
        self.remove_tab(from, t);
        let id = WindowId(self.next_window);
        self.next_window += 1;
        self.windows.push(WindowTabs {
            id,
            tabs: vec![t],
            active: Some(t),
        });
        Some(id)
    }

    /// Moves the tab back to the main window; drops the emptied window.
    pub fn redock(&mut self, t: TerminalId) -> bool {
        let Some(from) = self.window_of(t) else {
            return false;
        };
        if from == MAIN_WINDOW {
            return false;
        }
        self.remove_tab(from, t);
        self.windows
            .retain(|w| w.id == MAIN_WINDOW || !w.tabs.is_empty());
        if let Some(main) = self.window_mut(MAIN_WINDOW) {
            main.tabs.push(t);
            main.active = Some(t);
        }
        true
    }

    fn remove_tab(&mut self, window: WindowId, t: TerminalId) {
        if let Some(w) = self.window_mut(window) {
            let idx = w.tabs.iter().position(|x| *x == t);
            w.tabs.retain(|x| *x != t);
            if w.active == Some(t) {
                w.active =
                    idx.and_then(|i| w.tabs.get(i.min(w.tabs.len().saturating_sub(1))).copied());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::term::{default_shell, GridSize};

    #[test]
    fn detach_and_redock_keep_the_same_live_terminal() {
        let mut ws = Workspace::new();
        let h = TerminalHandle::spawn(
            &default_shell(),
            GridSize {
                cols: 100,
                lines: 30,
            },
            5000,
        )
        .expect("spawn");
        let id = ws.add_terminal(MAIN_WINDOW, h.clone());
        h.write(b"echo before-move\r");
        assert!(h.wait_for(Duration::from_secs(30), |m| m
            .screen_has_line("before-move")));
        let hist = h.with_model(|m| m.history_size());

        let w = ws.detach(id).expect("detach");
        assert_eq!(ws.window_of(id), Some(w));
        assert!(ws.window(MAIN_WINDOW).unwrap().tabs.is_empty());
        let in_detached = ws.terminal(id).unwrap();
        assert!(in_detached.same_as(&h));
        assert_eq!(in_detached.id(), id);
        assert!(in_detached.is_alive());
        assert_eq!(in_detached.with_model(|m| m.history_size()), hist);
        assert!(in_detached.with_model(|m| m.screen_has_line("before-move")));

        // The program keeps running while detached.
        h.write(b"echo while-detached\r");
        assert!(h.wait_for(Duration::from_secs(30), |m| m
            .screen_has_line("while-detached")));

        assert!(ws.redock(id));
        assert_eq!(ws.window_of(id), Some(MAIN_WINDOW));
        assert!(ws.window(w).is_none(), "emptied window removed");
        let back = ws.terminal(id).unwrap();
        assert!(back.same_as(&h));
        assert!(back.is_alive());
        assert!(back.with_model(|m| m.screen_has_line("before-move")));
        assert!(back.with_model(|m| m.screen_has_line("while-detached")));
        assert_eq!(ws.window(MAIN_WINDOW).unwrap().active, Some(id));
    }

    #[test]
    fn detach_rules() {
        let mut ws = Workspace::new();
        let h = TerminalHandle::spawn(
            &default_shell(),
            GridSize {
                cols: 80,
                lines: 24,
            },
            100,
        )
        .expect("spawn");
        let id = ws.add_terminal(MAIN_WINDOW, h);
        let w = ws.detach(id).unwrap();
        assert!(ws.detach(id).is_none(), "cannot detach twice");
        assert_eq!(ws.windows().len(), 2);
        assert!(ws.redock(id));
        assert!(!ws.redock(id));
        assert!(ws.window(w).is_none());
    }
}
