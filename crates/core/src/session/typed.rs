//! A Session whose agent is typed into a shell: the command line, and noticing that the agent
//! is gone while its shell lives on.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

/// A child of the shell that lives this long counts as the agent (shell profiles start short
/// helpers).
pub(super) const AGENT_AFTER: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
enum Quoting {
    PowerShell,
    Cmd,
    Fish,
    Posix,
}

fn quoting(shell: &str) -> Quoting {
    let file = shell.rsplit(['/', '\\']).next().unwrap_or(shell);
    let file = file.to_ascii_lowercase();
    match file.strip_suffix(".exe").unwrap_or(&file) {
        "pwsh" | "powershell" => Quoting::PowerShell,
        "cmd" => Quoting::Cmd,
        "fish" => Quoting::Fish,
        _ => Quoting::Posix,
    }
}

/// `word` as one argument in `how`; unchanged when no character means anything to a shell.
///
/// At `let mut out = String::from("'");`: PowerShell also ends a single-quoted string at the
/// typographic quotes.
fn quote(how: Quoting, word: &str) -> String {
    let plain = !word.is_empty()
        && word.chars().all(|c| {
            c.is_alphanumeric()
                || "-_./:+=".contains(c)
                || (c == '\\' && matches!(how, Quoting::PowerShell | Quoting::Cmd))
        })
        && !word.starts_with('=');
    if plain {
        return word.to_owned();
    }
    match how {
        Quoting::PowerShell => {
            let mut out = String::from("'");
            for c in word.chars() {
                if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
                    out.push(c);
                }
                out.push(c);
            }
            out + "'"
        }
        Quoting::Cmd => format!("\"{word}\""),
        Quoting::Fish => format!("'{}'", word.replace('\\', "\\\\").replace('\'', "\\'")),
        Quoting::Posix => format!("'{}'", word.replace('\'', "'\\''")),
    }
}

/// The line that runs `program args` in the interactive shell `shell` (its program name).
///
/// At `if matches!(how, Quoting::PowerShell) && …`: A quoted program is only a string to PowerShell
/// without the call operator.
pub(super) fn command_line(shell: &str, program: &str, args: &[String]) -> Result<String> {
    let how = quoting(shell);
    let words = std::iter::once(program).chain(args.iter().map(String::as_str));
    if words.clone().any(|w| w.chars().any(char::is_control)) {
        return Err(Error::Session(
            "the agent command has a control character".into(),
        ));
    }
    let mut line = words.map(|w| quote(how, w)).collect::<Vec<_>>().join(" ");
    if matches!(how, Quoting::PowerShell) && line.starts_with('\'') {
        line.insert_str(0, "& ");
    }
    Ok(line)
}

/// Follows the shell's child processes to tell whether the typed agent runs.
#[derive(Debug, Default)]
pub(super) struct AgentWatch {
    /// The typed command is Claude Code: once its process was seen, only that process counts
    /// (a shell's own long-lived helpers, such as `gitstatusd`, do not keep the Session open).
    claude: bool,
    claude_seen: bool,
    first_seen: HashMap<u32, Instant>,
    agent: HashSet<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Seen {
    NotYet,
    Running,
    Exited,
}

impl AgentWatch {
    /// `claude`: whether the typed command is Claude Code.
    pub(super) fn new(claude: bool) -> Self {
        Self {
            claude,
            ..Self::default()
        }
    }

    /// `children` of the shell, and whether a Claude Code process is anywhere below it.
    pub(super) fn observe(&mut self, children: &[u32], running: bool, now: Instant) -> Seen {
        if self.claude && running {
            self.claude_seen = true;
            return Seen::Running;
        }
        if self.claude_seen {
            return Seen::Exited;
        }
        self.first_seen.retain(|p, _| children.contains(p));
        for &pid in children {
            let since = *self.first_seen.entry(pid).or_insert(now);
            if now.duration_since(since) >= AGENT_AFTER {
                self.agent.insert(pid);
            }
        }
        if self.agent.is_empty() {
            Seen::NotYet
        } else if children.iter().any(|p| self.agent.contains(p)) {
            Seen::Running
        } else {
            Seen::Exited
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(shell: &str, program: &str, args: &[&str]) -> String {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        command_line(shell, program, &args).expect("line")
    }

    #[test]
    fn plain_words_are_typed_as_they_are() {
        for shell in ["pwsh.exe", "cmd.exe", "/bin/zsh", "/usr/bin/fish"] {
            assert_eq!(line(shell, "claude", &[]), "claude");
            assert_eq!(
                line(shell, "claude", &["--x", "a.json"]),
                "claude --x a.json"
            );
        }
    }

    #[test]
    fn each_shell_quotes_its_own_way() {
        let arg = "it's $a\\b";
        assert_eq!(
            line("powershell.exe", "claude", &[arg]),
            r"claude 'it''s $a\b'"
        );
        assert_eq!(
            line("/bin/bash", "claude", &[arg]),
            r"claude 'it'\''s $a\b'"
        );
        assert_eq!(line("fish", "claude", &[arg]), r"claude 'it\'s $a\\b'");
        assert_eq!(line("cmd.exe", "claude", &["a b"]), r#"claude "a b""#);
    }

    #[test]
    fn a_resumed_conversation_is_typed_as_it_is() {
        for shell in ["pwsh.exe", "cmd.exe", "/bin/bash", "fish"] {
            assert_eq!(
                line(shell, "claude", &["--resume", "0a1b-2c"]),
                "claude --resume 0a1b-2c"
            );
        }
    }

    #[test]
    fn a_quoted_program_is_called_in_powershell() {
        assert_eq!(
            line(r"C:\x\pwsh.exe", r"C:\Program Files\a.exe", &["-v"]),
            r"& 'C:\Program Files\a.exe' -v"
        );
        assert_eq!(line("/bin/sh", "/o p/a", &[]), "'/o p/a'");
    }

    #[test]
    fn control_characters_are_refused() {
        assert!(command_line("sh", "claude", &["a\nrm".into()]).is_err());
    }

    /// At `assert_eq!(w.observe(&[1], false, at(0)), …`: A profile helper that comes and goes is
    /// not the agent.
    #[test]
    fn the_agent_is_a_child_that_stays_and_exits_once_gone() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut w = AgentWatch::default();
        assert_eq!(w.observe(&[1], false, at(0)), Seen::NotYet);
        assert_eq!(w.observe(&[], false, at(1)), Seen::NotYet);
        assert_eq!(w.observe(&[2], false, at(2)), Seen::NotYet);
        assert_eq!(w.observe(&[2], false, at(5)), Seen::Running);
        assert_eq!(w.observe(&[2, 3], false, at(6)), Seen::Running);
        assert_eq!(w.observe(&[3], false, at(7)), Seen::Exited);
    }

    /// At `assert_eq!(w.observe(&[7, 2], true, t), …`: Seen at once, however short it lives; the
    /// shell's helper (7) does not keep it open.
    ///
    /// At `let mut w = AgentWatch::new(false);`: Another agent goes by the shell's children alone.
    #[test]
    fn a_claude_that_was_seen_is_over_as_soon_as_its_process_is_gone() {
        let t = Instant::now();
        let mut w = AgentWatch::new(true);
        assert_eq!(w.observe(&[7, 2], true, t), Seen::Running);
        assert_eq!(w.observe(&[7], false, t), Seen::Exited);
        let mut w = AgentWatch::new(false);
        assert_eq!(w.observe(&[2], true, t), Seen::NotYet);
    }
}
