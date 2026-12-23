//! A file's path as input for what runs in a terminal, and a paste whose text is not there yet.

use std::path::Path;

use super::input::InputHold;
use super::keys;
use super::{TermMode, TerminalHandle, default_shell};
use crate::shellcmd::program;

/// What reads the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathReader {
    Claude,
    PowerShell,
    Cmd,
    Posix,
}

impl PathReader {
    /// The reader for a shell started as `shell_program`.
    fn shell(shell_program: &str) -> Self {
        match program(shell_program).as_str() {
            "pwsh" | "powershell" => Self::PowerShell,
            "cmd" => Self::Cmd,
            _ => Self::Posix,
        }
    }
}

/// `path` quoted so that `reader` takes it as one path. `None` when it cannot be typed: a line
/// break or other control character, or a quote for `cmd`.
pub fn type_path(path: &str, reader: PathReader) -> Option<String> {
    if path
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return None;
    }
    let windows = matches!(reader, PathReader::PowerShell | PathReader::Cmd);
    let bare = !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_alphanumeric() || "_-./:".contains(c) || (windows && c == '\\'));
    Some(match reader {
        PathReader::Claude if path.contains(char::is_whitespace) => format!("\"{path}\""),
        PathReader::Claude => path.to_owned(),
        _ if bare => path.to_owned(),
        PathReader::PowerShell => {
            let mut out = String::from("'");
            for c in path.chars() {
                // PowerShell ends a single-quoted string at the typographic quotes too.
                if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
                    out.push(c);
                }
                out.push(c);
            }
            out.push('\'');
            out
        }
        // `%NAME%` is expanded inside quotes; a caret outside them stops it.
        PathReader::Cmd if path.contains('"') => return None,
        PathReader::Cmd => format!("\"{}\"", path.replace('%', "\"^%\"")),
        PathReader::Posix => format!("'{}'", path.replace('\'', r"'\''")),
    })
}

/// A paste's place in a terminal's input: what is typed after [`TerminalHandle::hold_paste`]
/// waits until this is filled or dropped.
pub struct HeldPaste {
    handle: TerminalHandle,
    hold: Option<InputHold>,
    reader: PathReader,
    bracketed: bool,
}

impl TerminalHandle {
    /// What would read a path typed now.
    pub fn path_reader(&self) -> PathReader {
        if self.runs_claude() {
            return PathReader::Claude;
        }
        match &self.spec().program {
            Some(p) => PathReader::shell(p),
            None => PathReader::shell(&default_shell().program),
        }
    }

    /// Keeps the place of a paste made now.
    pub fn hold_paste(&self) -> HeldPaste {
        let reader = self.path_reader();
        let bracketed = self.with_model(|m| {
            m.user_input();
            m.mode().contains(TermMode::BRACKETED_PASTE)
        });
        HeldPaste {
            handle: self.clone(),
            hold: self.0.input.hold(),
            reader,
            bracketed,
        }
    }
}

impl HeldPaste {
    /// Pastes `path` into the held place, without Enter. False when it cannot be typed.
    pub fn paste_path(self, path: &Path) -> bool {
        let Some(text) = path.to_str().and_then(|p| type_path(p, self.reader)) else {
            return false;
        };
        self.handle
            .note_text_input(u32::try_from(text.chars().count()).unwrap_or(u32::MAX));
        if let Some(hold) = self.hold {
            let claude = self.reader == PathReader::Claude;
            hold.fill(keys::paste_bytes(&text, self.bracketed, claude));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_gets_the_path_with_quotes_only_for_spaces() {
        let q = |p| type_path(p, PathReader::Claude);
        assert_eq!(q(r"C:\a\$x%y.png").as_deref(), Some(r"C:\a\$x%y.png"));
        assert_eq!(q("/a b/c.png").as_deref(), Some("\"/a b/c.png\""));
    }

    #[test]
    fn each_shell_quotes_by_its_own_rules() {
        let q = type_path;
        for reader in [PathReader::PowerShell, PathReader::Cmd] {
            assert_eq!(q(r"C:\a\b-1.png", reader).as_deref(), Some(r"C:\a\b-1.png"));
        }
        assert_eq!(
            q(r"C:\Jo's $a %b%\c.png", PathReader::PowerShell).as_deref(),
            Some(r"'C:\Jo''s $a %b%\c.png'")
        );
        assert_eq!(
            q("a\u{2019}b", PathReader::PowerShell).as_deref(),
            Some("'a\u{2019}\u{2019}b'")
        );
        assert_eq!(
            q(r"C:\Jo's $a %b%\c.png", PathReader::Cmd).as_deref(),
            Some(r#""C:\Jo's $a "^%"b"^%"\c.png""#)
        );
        assert_eq!(
            q("/h/Jo's $a %b/c.png", PathReader::Posix).as_deref(),
            Some(r"'/h/Jo'\''s $a %b/c.png'")
        );
        assert_eq!(q(r"a\b", PathReader::Posix).as_deref(), Some(r"'a\b'"));
    }

    #[test]
    fn what_cannot_be_typed_is_refused() {
        for reader in [
            PathReader::Claude,
            PathReader::PowerShell,
            PathReader::Cmd,
            PathReader::Posix,
        ] {
            for path in ["a\nb", "a\rb", "a\x1bb", "a\u{2028}b"] {
                assert_eq!(type_path(path, reader), None);
            }
        }
        assert_eq!(type_path("a\"b", PathReader::Cmd), None);
    }

    #[test]
    fn shells_are_told_apart_by_name() {
        assert_eq!(PathReader::shell("pwsh.exe"), PathReader::PowerShell);
        assert_eq!(
            PathReader::shell(r"C:\Windows\System32\cmd.exe"),
            PathReader::Cmd
        );
        assert_eq!(PathReader::shell("/usr/bin/zsh"), PathReader::Posix);
    }
}
