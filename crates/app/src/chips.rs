//! Header chips: one per running Session of this Kiln process (pure model, no GPUI).

use std::collections::HashMap;

use kiln_core::gitinfo::GitInfo;
use kiln_core::session::{Binding, SessionRecord, SessionState};
use kiln_core::terminal::TerminalId;
use kiln_core::windows::{WindowId, Windows};

/// Longest ticket title shown on a chip, in characters.
pub const TITLE_CHARS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub session: String,
    pub terminal: TerminalId,
    /// The window holding the Session's terminal.
    pub window: WindowId,
    pub binding: Binding,
    /// The Ticket or External ticket ID, or "Scratch".
    pub label: String,
    /// Short ticket title (empty for Scratch or when unknown).
    pub title: String,
    pub state: SessionState,
    pub repo: Option<String>,
    pub worktree: Option<String>,
    pub branch: Option<String>,
}

/// The binding the UI shows: with Tickets off every Session looks like a Scratch one.
pub fn shown_binding(binding: &Binding, tickets: bool) -> Binding {
    if tickets {
        binding.clone()
    } else {
        Binding::Scratch
    }
}

impl Chip {
    /// Drops the Ticket from the chip (Tickets are off).
    pub fn hide_ticket(&mut self) {
        self.binding = shown_binding(&self.binding, false);
        self.label = self.binding.label();
        self.title.clear();
    }
}

/// `text` cut to `max` characters, with an ellipsis when cut.
pub fn short_title(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// Lower-case key for the title map.
pub fn title_key(id: &str) -> String {
    id.to_ascii_lowercase()
}

/// Chips for the Sessions of workspace `ws_key` that are not ended and whose terminal lives in
/// this process (`own_pid`) and in one of `windows`; oldest first. `titles` maps
/// [`title_key`] to a title and `git` maps a Session's `cwd` to what git said about it.
pub fn build(
    sessions: &[SessionRecord],
    ws_key: &str,
    own_pid: u32,
    windows: &Windows,
    titles: &HashMap<String, String>,
    git: &HashMap<String, GitInfo>,
) -> Vec<Chip> {
    let mut chips: Vec<Chip> = sessions
        .iter()
        .filter(|s| s.workspace == ws_key && s.state != SessionState::Ended)
        .filter(|s| s.pid.is_none_or(|p| p == own_pid))
        .filter_map(|s| {
            let terminal = TerminalId(s.terminal?);
            let window = windows.window_of(terminal)?;
            let info = git.get(&s.cwd).cloned().unwrap_or_default();
            let title = s
                .binding
                .id()
                .and_then(|id| titles.get(&title_key(id)))
                .map(|t| short_title(t, TITLE_CHARS))
                .unwrap_or_default();
            Some(Chip {
                session: s.id.clone(),
                terminal,
                window,
                binding: s.binding.clone(),
                label: s.binding.label(),
                title,
                state: s.state,
                repo: info.repo,
                worktree: info.worktree,
                branch: s.branch.clone().or(info.branch),
            })
        })
        .collect();
    chips.reverse();
    chips
}

#[cfg(test)]
mod tests {
    use super::*;
    use kiln_core::layout::{Tab, TabSpec};
    use kiln_core::time::OffsetDateTime;

    fn record(
        id: &str,
        binding: Binding,
        terminal: Option<u64>,
        state: SessionState,
    ) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            state,
            binding,
            workspace: "ws".into(),
            cwd: "/w/repo".into(),
            agent: "claude".into(),
            branch: None,
            terminal,
            pid: Some(7),
            started_at: OffsetDateTime::UNIX_EPOCH,
            last_event_at: None,
            ended_at: None,
            end_reason: None,
            exit_code: None,
            agent_session: None,
            events: 0,
            subagent_events: 0,
            prompts: 0,
            tools: 0,
            skipped_lines: 0,
        }
    }

    #[test]
    fn with_tickets_off_a_ticket_session_shows_as_scratch() {
        let ticket = Binding::Ticket("kiln-2".into());
        assert_eq!(shown_binding(&ticket, true), ticket);
        assert_eq!(shown_binding(&ticket, false), Binding::Scratch);
    }

    fn windows_with(terminals: &[u64]) -> Windows {
        let mut w = Windows::new();
        for t in terminals {
            w.add_tab(
                kiln_core::windows::MAIN_WINDOW,
                Tab {
                    terminal: TerminalId(*t),
                    spec: TabSpec::default(),
                },
            );
        }
        w
    }

    #[test]
    fn titles_are_cut_with_an_ellipsis() {
        assert_eq!(short_title("Short", 24), "Short");
        assert_eq!(
            short_title("A very long ticket title that keeps going", 12),
            "A very long\u{2026}"
        );
        assert_eq!(short_title("  padded  ", 24), "padded");
    }

    #[test]
    fn one_chip_per_running_session_of_this_process() {
        let windows = windows_with(&[1, 2, 3]);
        let mut other_ws = record("e", Binding::Scratch, Some(3), SessionState::Running);
        other_ws.workspace = "else".into();
        let mut other_pid = record("f", Binding::Scratch, Some(3), SessionState::Running);
        other_pid.pid = Some(8);
        let sessions = vec![
            record("d", Binding::Scratch, Some(99), SessionState::Running), // no such terminal
            other_ws,
            other_pid,
            record(
                "c",
                Binding::Ticket("kiln-2".into()),
                Some(2),
                SessionState::Starting,
            ),
            record("b", Binding::Scratch, Some(1), SessionState::Ended),
            record(
                "a",
                Binding::External {
                    id: "UX-12".into(),
                    url: String::new(),
                },
                Some(1),
                SessionState::Running,
            ),
        ];
        let titles = HashMap::from([
            (
                title_key("KILN-2"),
                "Fix the parser properly and completely".to_owned(),
            ),
            (title_key("ux-12"), "Login".to_owned()),
        ]);
        let git = HashMap::from([(
            "/w/repo".to_owned(),
            GitInfo {
                repo: Some("repo".into()),
                branch: Some("main".into()),
                worktree: Some("wt".into()),
            },
        )]);
        let chips = build(&sessions, "ws", 7, &windows, &titles, &git);
        let got: Vec<(&str, &str, &str)> = chips
            .iter()
            .map(|c| (c.session.as_str(), c.label.as_str(), c.title.as_str()))
            .collect();
        // Oldest first: the list is newest first.
        assert_eq!(
            got,
            [
                ("a", "UX-12", "Login"),
                ("c", "kiln-2", "Fix the parser properly\u{2026}")
            ]
        );
        assert_eq!(chips[0].repo.as_deref(), Some("repo"));
        assert_eq!(chips[0].worktree.as_deref(), Some("wt"));
        assert_eq!(chips[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn scratch_chip_and_recorded_branch_wins() {
        let windows = windows_with(&[1]);
        let mut s = record("a", Binding::Scratch, Some(1), SessionState::Running);
        s.branch = Some("ux-1-fix".into());
        let git = HashMap::from([(
            "/w/repo".to_owned(),
            GitInfo {
                branch: Some("other".into()),
                ..GitInfo::default()
            },
        )]);
        let chips = build(&[s], "ws", 7, &windows, &HashMap::new(), &git);
        assert_eq!(chips[0].label, "Scratch");
        assert_eq!(chips[0].title, "");
        assert_eq!(chips[0].branch.as_deref(), Some("ux-1-fix"));
        assert_eq!(chips[0].window, kiln_core::windows::MAIN_WINDOW);
    }
}
