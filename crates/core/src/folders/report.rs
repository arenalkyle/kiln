//! What a shell says about its own folder: the `OSC 9;9` and `OSC 7` escape sequences in a
//! terminal's output, and the prompt hook that makes PowerShell send one.

use std::path::{Path, PathBuf};

/// Longest sequence kept; anything longer is not a folder report.
const MAX_OSC: usize = 4096;

/// Wraps the user's PowerShell prompt so it reports the location. `Set-Location` does not move
/// the process's current folder, so this is the only way to know it. No double quotes: the
/// script travels as one command line argument.
const POWERSHELL_HOOK: &str = "$global:__KilnPrompt = $function:prompt; \
     function global:prompt { \
     $p = (& $global:__KilnPrompt) -join ''; \
     $l = $executionContext.SessionState.Path.CurrentLocation; \
     if ($l.Provider.Name -eq 'FileSystem') { \
     [string][char]27 + ']9;9;' + $l.ProviderPath + [char]7 + $p } else { $p } }";

/// True for `pwsh` and `powershell`, with or without folder and `.exe`.
pub fn is_powershell(program: &str) -> bool {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    matches!(name, "pwsh" | "powershell")
}

/// `args` plus the prompt hook, for an interactive PowerShell. `None` for another program, or
/// when the arguments ask it to run something.
pub fn powershell_args(program: &str, args: &[String]) -> Option<Vec<String>> {
    let interactive = |a: &String| {
        ["-nologo", "-noprofile", "-noexit"]
            .iter()
            .any(|f| a.eq_ignore_ascii_case(f))
    };
    if !is_powershell(program) || !args.iter().all(interactive) {
        return None;
    }
    let mut out = args.to_vec();
    if !out.iter().any(|a| a.eq_ignore_ascii_case("-noexit")) {
        out.push("-NoExit".into());
    }
    out.push("-Command".into());
    out.push(POWERSHELL_HOOK.into());
    Some(out)
}

#[derive(Debug, Clone, Copy, Default)]
enum State {
    #[default]
    Text,
    Escape,
    Osc,
    /// `ESC` inside an OSC: the start of the `ESC \` terminator.
    OscEscape,
}

/// Finds folder reports in a terminal's output, also when split across reads.
#[derive(Debug, Default)]
pub struct ReportScanner {
    state: State,
    buf: Vec<u8>,
}

impl ReportScanner {
    /// The last folder reported in `bytes`, if any.
    pub fn feed(&mut self, bytes: &[u8]) -> Option<PathBuf> {
        let mut found = None;
        for &b in bytes {
            self.state = match (self.state, b) {
                (State::Text | State::Escape | State::OscEscape, 0x1b) => State::Escape,
                (State::Escape, b']') => {
                    self.buf.clear();
                    State::Osc
                }
                (State::Osc, 0x07) | (State::OscEscape, b'\\') => {
                    found = parse(&self.buf).or(found);
                    State::Text
                }
                (State::Osc, 0x1b) => State::OscEscape,
                (State::Osc, _) if self.buf.len() < MAX_OSC && b >= 0x20 => {
                    self.buf.push(b);
                    State::Osc
                }
                _ => State::Text,
            };
        }
        found
    }
}

/// At `let local = gethostname::gethostname();`: Another host's path (a shell over ssh) says
/// nothing about this machine.
///
/// At `match path.strip_prefix('/')`: `/C:/dir` on Windows.
fn parse(osc: &[u8]) -> Option<PathBuf> {
    let text = std::str::from_utf8(osc).ok()?;
    if let Some(path) = text.strip_prefix("9;9;") {
        return usable(path.trim_matches('"'));
    }
    let url = text.strip_prefix("7;file://")?;
    let (host, path) = url.split_at(url.find('/')?);
    let local = gethostname::gethostname();
    let local = local.to_string_lossy();
    if !(host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.eq_ignore_ascii_case(&local))
    {
        return None;
    }
    let path = percent_decode(path)?;
    match path.strip_prefix('/') {
        Some(rest) if cfg!(windows) && rest.as_bytes().get(1) == Some(&b':') => usable(rest),
        _ => usable(&path),
    }
}

/// Absolute paths only. Network paths are refused: terminal output is untrusted, and looking
/// into one can stall or send the user's credentials.
fn usable(path: &str) -> Option<PathBuf> {
    let network = cfg!(windows) && (path.starts_with(r"\\") || path.starts_with("//"));
    (!network && Path::new(path).is_absolute()).then(|| PathBuf::from(path))
}

fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            let hex = std::str::from_utf8(&hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn abs(tail: &str) -> String {
        if cfg!(windows) {
            format!(r"C:\{tail}")
        } else {
            format!("/{tail}")
        }
    }

    #[test]
    fn finds_reports_split_anywhere() {
        let dir = abs("a b");
        let bytes = format!("x\x1b]0;title\x07\x1b]9;9;\"{dir}\"\x07y").into_bytes();
        for cut in 0..bytes.len() {
            let mut s = ReportScanner::default();
            let first = s.feed(&bytes[..cut]);
            let found = s.feed(&bytes[cut..]).or(first);
            assert_eq!(found, Some(PathBuf::from(&dir)), "cut at {cut}");
        }
    }

    #[test]
    fn osc7_is_decoded_and_other_hosts_are_ignored() {
        let mut s = ReportScanner::default();
        let url = if cfg!(windows) { "/C:/a%20b" } else { "/a%20b" };
        let want = if cfg!(windows) { "C:/a b" } else { "/a b" };
        let got = s.feed(format!("\x1b]7;file://localhost{url}\x1b\\").as_bytes());
        assert_eq!(got, Some(PathBuf::from(want)));
        let remote = format!("\x1b]7;file://elsewhere.invalid{url}\x07");
        assert_eq!(s.feed(remote.as_bytes()), None);
    }

    #[test]
    fn relative_network_and_notification_sequences_are_ignored() {
        let mut s = ReportScanner::default();
        assert_eq!(s.feed(b"\x1b]9;9;rel\x07\x1b]9;hello\x07"), None);
        if cfg!(windows) {
            assert_eq!(s.feed(b"\x1b]9;9;\\\\host\\share\x07"), None);
        }
    }

    #[test]
    fn only_an_interactive_powershell_gets_the_hook() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let got = powershell_args("pwsh.exe", &args(&["-NoLogo"])).unwrap();
        assert_eq!(&got[..3], &args(&["-NoLogo", "-NoExit", "-Command"])[..]);
        assert!(powershell_args("/usr/bin/pwsh", &[]).is_some());
        assert!(powershell_args("powershell.exe", &args(&["-Command", "ls"])).is_none());
        assert!(powershell_args("cmd.exe", &[]).is_none());
    }
}
