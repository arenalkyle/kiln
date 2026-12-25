//! Which terminal wants the user, and whether to say so: feeds what each terminal signals, the
//! hook events of Kiln's own Sessions and new Decision cards through [`kiln_core::notify`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use gpui::Context;
use kiln_core::attention::SessionAttention;
use kiln_core::cards::{Card, CardKind};
use kiln_core::limit_alert::{self, LimitAlert};
use kiln_core::notify::{Gate, Reason, hook_signals, message};
use kiln_core::session::SessionState;
use kiln_core::terminal::{Signal, TerminalId};
use kiln_core::time::OffsetDateTime;
use kiln_core::windows::WindowId;

use crate::notifier::{Desktop, Notice};
use crate::session_bar::Launch;
use crate::sound::{self, Sound};
use crate::start_box::{FIRST_NAME, account_name};
use crate::terminal_area::TerminalArea;

/// What [`TerminalArea`] keeps for this.
#[derive(Default)]
pub struct Notifications {
    gates: HashMap<TerminalId, Gate>,
    /// The Kiln window that has the keyboard; `None` while another program has it.
    active: Option<WindowId>,
    /// Open Decision cards already seen; `None` before the first read, whose cards are old.
    decisions: Option<HashSet<String>>,
    /// The 5-hour warning of each account (`None` is the first).
    limits: BTreeMap<Option<String>, LimitAlert>,
}

impl Notifications {
    /// No Kiln window is left to have the keyboard.
    pub(crate) fn no_window_active(&mut self) {
        self.active = None;
    }

    pub fn forget(&mut self, id: TerminalId) {
        self.gates.remove(&id);
    }
}

/// When the user last typed into a terminal, on the monotonic clock.
fn instant_of(at: OffsetDateTime) -> Option<Instant> {
    let ago = std::time::Duration::try_from(OffsetDateTime::now_utc() - at).unwrap_or_default();
    Instant::now().checked_sub(ago)
}

impl TerminalArea {
    /// A Kiln window got or lost the keyboard.
    pub fn set_window_active(&mut self, window: WindowId, active: bool) {
        // Only a change shows the user: a window can keep the keyboard of an empty room.
        if active != (self.notifications.active == Some(window)) {
            self.awake.seen(Instant::now());
        }
        if active {
            self.notifications.active = Some(window);
        } else if self.notifications.active == Some(window) {
            self.notifications.active = None;
        }
    }

    /// Whether desktop notifications are held back: a Kiln window has the keyboard, so the user
    /// is looking at Kiln, or Kiln is muted. What is held back is not sent later.
    fn looking_at(&self) -> bool {
        self.notifications.active.is_some() || self.settings().is_some_and(|s| s.muted)
    }

    /// Takes what terminal `id` signalled since the last call.
    ///
    /// At `if signal == Signal::Bell && (t.reports_status() …`: Only Claude's bells: a shell rings
    /// on a failed completion. None from a program that reports its status, which would say the
    /// same twice.
    pub fn terminal_signals(&mut self, id: TerminalId, cx: &mut Context<Self>) {
        let Some(t) = self.service().get(id) else {
            return;
        };
        for signal in t.take_signals() {
            if signal == Signal::Bell && (t.reports_status() || self.kind(id) != Launch::Claude) {
                continue;
            }
            self.idle.signalled(id, signal);
            self.signal(id, signal, cx);
        }
    }

    fn signal(&mut self, id: TerminalId, signal: Signal, cx: &mut Context<Self>) {
        let looking = self.looking_at();
        let typed = self
            .service()
            .get(id)
            .and_then(|t| t.text_inputs().last().and_then(|i| instant_of(i.at)));
        let gate = self.notifications.gates.entry(id).or_default();
        let Some(reason) = Reason::of(signal) else {
            gate.busy();
            return;
        };
        let due = gate.attention(reason, looking, typed, Instant::now());
        if let Some(sound) = sound_of(reason)
            && due.sound
            && self.settings().is_some_and(|s| sound.enabled(&s))
        {
            sound::play(sound, cx);
        }
        if due.toast {
            self.notify_user(id, reason, cx);
        }
    }

    /// The hook events of Kiln's own Sessions, after a poll; `before` is the previous one.
    ///
    /// At `if s.state == SessionState::Ended`: An ended Session's last event is its exit, not a
    /// finished turn.
    ///
    /// At `if !self.service().get(id).is_some_and(|t| …`: A status report is prompter and already
    /// came.
    pub fn session_signals(
        &mut self,
        before: &HashMap<String, SessionAttention>,
        cx: &mut Context<Self>,
    ) {
        let none = SessionAttention::default();
        let mut due = Vec::new();
        for s in self.sessions() {
            if s.state == SessionState::Ended {
                continue;
            }
            let Some(now) = self.attention().get(&s.id) else {
                continue;
            };
            let signal = hook_signals(before.get(&s.id).unwrap_or(&none), now);
            if let (Some(signal), Some((_, id))) = (signal, self.session_terminal(&s.id)) {
                due.push((id, signal));
            }
        }
        for (id, signal) in due {
            if !self.service().get(id).is_some_and(|t| t.reports_status()) {
                self.signal(id, signal, cx);
            }
        }
    }

    /// Decision cards raised since the last poll.
    pub fn decision_signals(&mut self, cards: &[Card], cx: &mut Context<Self>) {
        let open: Vec<&Card> = cards
            .iter()
            .filter(|c| c.is_open() && c.kind == CardKind::Decision)
            .collect();
        let ids = open.iter().map(|c| c.id.clone()).collect();
        let Some(seen) = self.notifications.decisions.replace(ids) else {
            return;
        };
        let due: Vec<TerminalId> = open
            .iter()
            .filter(|c| !seen.contains(&c.id))
            .filter_map(|c| {
                let session = c.session.as_ref()?.to_string();
                Some(self.session_terminal(&session)?.1)
            })
            .collect();
        for id in due {
            self.notify_user(id, Reason::Decision, cx);
        }
    }

    /// Warns once per window that an account's 5-hour limit is nearly used up, after a poll: by
    /// a desktop notification, or on the notice line when none is sent. With more than one
    /// account the warning names it.
    pub fn check_limit(&mut self, cx: &mut Context<Self>) {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let further = self.settings().map(|s| s.accounts.clone());
        let further = further.unwrap_or_default();
        let several = !further.is_empty();
        let first = std::iter::once((None, FIRST_NAME.to_owned()));
        let others = further
            .iter()
            .map(|a| (Some(a.id.clone()), account_name(a)));
        let mut lines = Vec::new();
        for (id, name) in first.chain(others) {
            let limits = self.usage().of(id.as_deref()).limits;
            let alert = self.notifications.limits.entry(id).or_default();
            let Some(used) = alert.check(&limits, now) else {
                continue;
            };
            let resets_at = limits.five_hour.and_then(|l| l.resets_at);
            let (mut title, body) = limit_alert::message(used, resets_at, now);
            if several {
                title = format!("{name}: {title}");
            }
            if self.may_notify() {
                self.show_notice(None, title, body, false, cx);
            } else if body.is_empty() {
                lines.push(title);
            } else {
                lines.push(format!("{title}. {body}"));
            }
        }
        if !lines.is_empty() {
            self.set_notice(lines.join(" \u{b7} "), cx);
        }
    }

    /// Whether a desktop notification may be shown now: they are on and
    /// [`Self::looking_at`] does not hold them back.
    fn may_notify(&self) -> bool {
        !self.looking_at() && self.settings().is_some_and(|s| s.notifications)
    }

    /// The one way to [`Desktop`]: shows nothing unless [`Self::may_notify`].
    fn show_notice(
        &self,
        terminal: Option<TerminalId>,
        title: String,
        body: String,
        silent: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.may_notify() {
            return;
        }
        if let Some(desktop) = cx.try_global::<Desktop>() {
            let notice = Notice {
                terminal,
                title,
                body,
                silent,
            };
            desktop.0.clone().show(notice, self.clicked().clone());
        }
    }

    /// At `let silent = sound_of(reason).is_some_and(|s| …`: Silent where Kiln chimes itself.
    fn notify_user(&mut self, id: TerminalId, reason: Reason, cx: &mut Context<Self>) {
        let Some(settings) = self.settings() else {
            return;
        };
        if reason.is_finish() && !settings.notify_when_finished {
            return;
        }
        let silent = sound_of(reason).is_some_and(|s| s.enabled(&settings));
        self.send_notice(id, silent, cx, |number, folder| {
            message(reason, number, folder)
        });
    }

    /// Shows the notification about terminal `id` that `text` writes from its Session number
    /// and folder, unless [`Self::may_notify`] says no.
    pub(crate) fn send_notice(
        &mut self,
        id: TerminalId,
        silent: bool,
        cx: &mut Context<Self>,
        text: impl FnOnce(u32, Option<&str>) -> (String, String),
    ) {
        if !self.may_notify() {
            return;
        }
        let Some(number) = self
            .numbers()
            .list()
            .into_iter()
            .find_map(|(n, t)| (t == id).then_some(n))
        else {
            return;
        };
        let folder = self
            .header(id)
            .and_then(|h| h.folder.clone())
            .unwrap_or_else(|| self.cwd().to_path_buf());
        let folder = folder.file_name().map(|n| n.to_string_lossy().into_owned());
        let (title, body) = text(number, folder.as_deref());
        self.show_notice(Some(id), title, body, silent, cx);
    }
}

/// Kiln's chime for a reason, if it has one.
fn sound_of(reason: Reason) -> Option<Sound> {
    match reason {
        Reason::Permission | Reason::Input => Some(Sound::Permission),
        Reason::Finished => Some(Sound::Finished),
        Reason::Attention | Reason::Failed | Reason::Decision => None,
    }
}
