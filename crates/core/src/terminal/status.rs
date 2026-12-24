//! What a program says in its output about needing the user: the Program Status Protocol
//! (`OSC 7501`, which Claude Code 2.1.295+ speaks to terminals that answer its query), and the
//! older "look at me" signals: `BEL` and the `OSC 9`, `OSC 777;notify` and `OSC 99`
//! notifications. Only the states are kept; message text is never read.
//!
//! It also marks where a run's own screen starts and ends (see `run_screen`): private mode
//! 2031 and the shell's prompt reports.

use std::collections::BTreeMap;

/// The longest sequence the protocol allows.
const MAX_OSC: usize = 4096;
/// Records kept per terminal.
const MAX_RECORDS: usize = 64;
/// Parameter bytes of a CSI kept; a longer one is no mode list of interest.
const MAX_CSI: usize = 64;
/// The private mode Claude Code sets when it starts and resets when it ends.
const RUN_MODE: &[u8] = b"2031";

/// The answer to `OSC 7501;?`: this terminal reads status reports.
pub const STATUS_QUERY_REPLY: &[u8] = b"\x1b]7501;?\x1b\\";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// The program works.
    Busy,
    /// It waits on the user for an approval.
    NeedsPermission,
    /// It waits on the user for an answer (or a login).
    NeedsInput,
    /// It finished what it was doing.
    Finished,
    /// It failed and stopped.
    Failed,
    /// A bell or a terminal notification: it wants to be looked at, for an unknown reason.
    Bell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Status {
    /// In order of precedence over the other records.
    Idle,
    Done,
    Error,
    Working,
    Question,
    Permission,
}

#[derive(Clone, Copy, Debug, Default)]
enum State {
    #[default]
    Text,
    Escape,
    /// Inside a CSI.
    Csi,
    Osc,
    OscEscape,
    /// Inside a DCS, APC, PM or SOS string, whose bells are data.
    Str,
    StrEscape,
}

/// Reads one terminal's output, also when sequences are split across reads.
#[derive(Debug, Default)]
pub struct StatusScanner {
    state: State,
    buf: Vec<u8>,
    too_long: bool,
    records: BTreeMap<String, Status>,
    last: Option<Status>,
    reports: bool,
}

/// What one byte completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Signal(Signal),
    /// The program asks whether status reports are read.
    Query,
    /// A status report of any kind.
    Report,
    /// Private mode 2031 was set.
    RunStart,
    /// Private mode 2031 was reset.
    RunEnd,
    /// The shell reports a new prompt (`OSC 9;9`, `OSC 7` or `OSC 133;A`).
    Prompt,
}

impl StatusScanner {
    /// Whether the program ever sent a status report; its bells then add nothing.
    pub fn reports_status(&self) -> bool {
        self.reports
    }

    /// Everything found in `bytes`, each with the offset just past the byte that completed it.
    ///
    /// At `(State::Csi, 0x07) =>`: Controls act inside a CSI too.
    ///
    /// At `(State::Escape, b'c') =>`: RIS removes every record.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<(usize, Found)> {
        let mut out = Vec::new();
        for (i, &b) in bytes.iter().enumerate() {
            let mut found = None;
            self.state = match (self.state, b) {
                (State::Text, 0x07) => {
                    found = Some(Found::Signal(Signal::Bell));
                    State::Text
                }
                (State::Text, 0x1b) => State::Escape,
                (State::Text, _) => State::Text,
                (State::Escape | State::OscEscape | State::StrEscape, b']') => {
                    self.buf.clear();
                    self.too_long = false;
                    State::Osc
                }
                (
                    State::Escape | State::OscEscape | State::StrEscape,
                    b'P' | b'_' | b'^' | b'X',
                ) => State::Str,
                (State::Escape | State::OscEscape, b'[') => {
                    self.buf.clear();
                    self.too_long = false;
                    State::Csi
                }
                (State::Csi, 0x07) => {
                    found = Some(Found::Signal(Signal::Bell));
                    State::Csi
                }
                (State::Csi, 0x1b) => State::Escape,
                (State::Csi, 0x18 | 0x1a) => State::Text,
                (State::Csi, 0x20..=0x3f) => {
                    if self.buf.len() < MAX_CSI {
                        self.buf.push(b);
                    } else {
                        self.too_long = true;
                    }
                    State::Csi
                }
                (State::Csi, 0x40..=0x7e) => {
                    if !self.too_long {
                        found = self.run_mode(b);
                    }
                    State::Text
                }
                (State::Csi, 0x80..) => State::Text,
                (State::Csi, _) => State::Csi,
                (State::Escape, b'c') => {
                    self.records.clear();
                    self.last = None;
                    State::Text
                }
                (State::Osc, 0x07) | (State::OscEscape, b'\\') => {
                    if !self.too_long {
                        if let Some(f) = self.marker() {
                            out.push((i + 1, f));
                        }
                        found = self.osc();
                    }
                    State::Text
                }
                (State::Osc, 0x1b) => State::OscEscape,
                (State::Osc, 0x18 | 0x1a) => State::Text,
                (State::Osc, _) => {
                    if self.buf.len() < MAX_OSC {
                        self.buf.push(b);
                    } else {
                        self.too_long = true;
                    }
                    State::Osc
                }
                (State::Str, 0x1b) => State::StrEscape,
                (State::Str, 0x18 | 0x1a) | (State::StrEscape, b'\\') => State::Text,
                (State::Str | State::StrEscape, _) => State::Str,
                (State::Escape | State::OscEscape, 0x1b) => State::Escape,
                (State::Escape | State::OscEscape, _) => State::Text,
            };
            if let Some(f) = found {
                out.push((i + 1, f));
            }
        }
        out
    }

    /// `CSI ? ... h` or `l` holding the run mode. Intermediate bytes fail the digit match.
    fn run_mode(&self, last: u8) -> Option<Found> {
        let modes = self.buf.strip_prefix(b"?")?;
        if !modes.split(|b| *b == b';').any(|m| m == RUN_MODE) {
            return None;
        }
        match last {
            b'h' => Some(Found::RunStart),
            b'l' => Some(Found::RunEnd),
            _ => None,
        }
    }

    /// What an OSC says besides its signal.
    fn marker(&self) -> Option<Found> {
        let text = std::str::from_utf8(&self.buf).ok()?;
        let (code, rest) = text.split_once(';').unwrap_or((text, ""));
        match code {
            "7501" if rest != "?" => Some(Found::Report),
            "7" => Some(Found::Prompt),
            "9" if rest.starts_with("9;") => Some(Found::Prompt),
            "133" if rest == "A" || rest.starts_with("A;") => Some(Found::Prompt),
            _ => None,
        }
    }

    /// At `"9" if !rest.is_empty()`: `9;<number>;...` is ConEmu's family (progress, current
    /// folder), not a notification.
    ///
    /// At `"133" if rest == "A" || rest.starts_with("A;") =>`: A new shell prompt: whatever worked
    /// or waited is gone.
    fn osc(&mut self) -> Option<Found> {
        let text = std::str::from_utf8(&self.buf).ok()?;
        let (code, rest) = text.split_once(';').unwrap_or((text, ""));
        match code {
            "7501" if rest == "?" => Some(Found::Query),
            "7501" => {
                let report = rest.to_owned();
                self.report(&report).map(Found::Signal)
            }
            "9" if !rest.is_empty()
                && !rest
                    .split(';')
                    .next()
                    .is_some_and(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit())) =>
            {
                Some(Found::Signal(Signal::Bell))
            }
            "777" if rest.starts_with("notify;") => Some(Found::Signal(Signal::Bell)),
            "99" if !rest.is_empty() => Some(Found::Signal(Signal::Bell)),
            "133" if rest == "A" || rest.starts_with("A;") => {
                self.records
                    .retain(|_, s| matches!(s, Status::Done | Status::Error));
                self.changed().map(Found::Signal)
            }
            _ => None,
        }
    }

    /// At `self.last = self.records.values().max().copied();`: Cleared is not finished: a program
    /// clears its status when it quits.
    fn report(&mut self, body: &str) -> Option<Signal> {
        let (mut state, mut kind, mut id) = (None, None, "");
        for pair in body.split(':') {
            match pair.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("state", v)) => state = Some(v),
                Some(("kind", v)) => kind = Some(v),
                Some(("id", v)) => id = v,
                _ => {}
            }
        }
        let status = match state? {
            "idle" => Status::Idle,
            "working" => Status::Working,
            "done" => Status::Done,
            "error" => Status::Error,
            "blocked" if kind == Some("permission") => Status::Permission,
            "blocked" => Status::Question,
            "clear" => {
                if id.is_empty() {
                    self.records.clear();
                } else {
                    let below = format!("{id}/");
                    self.records
                        .retain(|k, _| k != id && !k.starts_with(&below));
                }
                self.reports = true;
                self.last = self.records.values().max().copied();
                return None;
            }
            _ => return None,
        };
        self.reports = true;
        if self.records.len() < MAX_RECORDS || self.records.contains_key(id) {
            self.records.insert(id.to_owned(), status);
        }
        self.changed()
    }

    /// The signal for a change of the most pressing status.
    ///
    /// At `Status::Idle => (before == …`: At rest after work is a finished turn; at rest from the
    /// start is nothing.
    fn changed(&mut self) -> Option<Signal> {
        let now = self.records.values().max().copied();
        let before = std::mem::replace(&mut self.last, now);
        if now == before {
            return None;
        }
        match now? {
            Status::Permission => Some(Signal::NeedsPermission),
            Status::Question => Some(Signal::NeedsInput),
            Status::Working => Some(Signal::Busy),
            Status::Error => Some(Signal::Failed),
            Status::Done => Some(Signal::Finished),
            Status::Idle => (before == Some(Status::Working)).then_some(Signal::Finished),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signals(s: &mut StatusScanner, bytes: &str) -> Vec<Signal> {
        s.feed(bytes.as_bytes())
            .into_iter()
            .filter_map(|(_, f)| match f {
                Found::Signal(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    fn report(body: &str) -> String {
        format!("\x1b]7501;{body}\x1b\\")
    }

    #[test]
    fn a_turn_is_busy_then_blocked_then_busy_then_finished() {
        let mut s = StatusScanner::default();
        assert_eq!(signals(&mut s, &report("state=idle:app=claude-code")), []);
        assert_eq!(signals(&mut s, &report("state=working")), [Signal::Busy]);
        assert_eq!(signals(&mut s, &report("state=working:progress=5")), []);
        assert_eq!(
            signals(&mut s, &report("state=blocked:kind=permission:msg=eA==")),
            [Signal::NeedsPermission]
        );
        assert_eq!(signals(&mut s, &report("state=working")), [Signal::Busy]);
        assert_eq!(signals(&mut s, &report("state=idle")), [Signal::Finished]);
        assert_eq!(
            signals(&mut s, &report("state=blocked:kind=question")),
            [Signal::NeedsInput]
        );
        assert_eq!(signals(&mut s, &report("state=done")), [Signal::Finished]);
        assert!(s.reports_status());
    }

    #[test]
    fn clearing_on_exit_is_not_finishing_and_children_count() {
        let mut s = StatusScanner::default();
        signals(&mut s, &report("state=working"));
        assert_eq!(signals(&mut s, &report("state=clear")), []);
        assert_eq!(signals(&mut s, &report("state=idle")), []);
        signals(&mut s, &report("state=working"));
        assert_eq!(
            signals(&mut s, &report("state=blocked:kind=permission:id=a/b")),
            [Signal::NeedsPermission]
        );
        assert_eq!(signals(&mut s, &report("state=clear:id=a")), []);
        assert_eq!(signals(&mut s, &report("state=done")), [Signal::Finished]);
    }

    #[test]
    fn the_query_is_found_with_its_end_and_across_reads() {
        let mut s = StatusScanner::default();
        let bytes = b"ab\x1b]7501;?\x1b\\\x1b[c";
        assert_eq!(s.feed(bytes), [(12, Found::Query)]);
        assert!(s.feed(b"\x1b]75").is_empty());
        assert_eq!(s.feed(b"01;?\x07"), [(5, Found::Query)]);
        assert!(!s.reports_status());
    }

    #[test]
    fn bells_and_notifications_are_found_but_terminators_and_data_are_not() {
        let mut s = StatusScanner::default();
        for yes in [
            "\x07",
            "\x1b]9;Claude needs you\x07",
            "\x1b]777;notify;Claude;done\x1b\\",
            "\x1b]99;i=1:d=0;hi\x1b\\",
        ] {
            assert_eq!(signals(&mut s, yes), [Signal::Bell], "{yes:?}");
        }
        for no in [
            "\x1b]0;title\x07",
            "\x1b]9;4;1;50\x07",
            "\x1b]9;9;C:\\x\x07",
            "\x1bPdata\x07more\x1b\\",
            "plain text",
        ] {
            assert_eq!(signals(&mut s, no), [], "{no:?}");
        }
        assert!(!s.reports_status());
    }

    #[test]
    fn a_new_prompt_and_a_reset_drop_records() {
        let mut s = StatusScanner::default();
        signals(&mut s, &report("state=blocked"));
        assert_eq!(signals(&mut s, "\x1b]133;A\x07"), []);
        assert_eq!(
            signals(&mut s, &report("state=blocked")),
            [Signal::NeedsInput]
        );
        signals(&mut s, "\x1bc");
        assert_eq!(
            signals(&mut s, &report("state=blocked")),
            [Signal::NeedsInput]
        );
    }
}
