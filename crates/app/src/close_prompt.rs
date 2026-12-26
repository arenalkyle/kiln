//! The question before closing what still works (31.2): a banner above that terminal's pane, or
//! above all panes of the main window for quitting. It goes by itself when the work ends.

use std::cell::Cell;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, IntoElement, KeyBinding,
    KeyDownEvent, SharedString, Task, Window, actions, div, prelude::*,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{ActiveTheme, Sizable};
use kiln_core::folders::ProcessTable;
use kiln_core::layout::PaneId;
use kiln_core::terminal::TerminalId;
use kiln_core::windows::{MAIN_WINDOW, WindowId};
use kiln_core::work::Work;

use crate::background;
use crate::motion::wipe_in;
use crate::session_bar::Launch;
use crate::terminal_area::{AreaEvent, TerminalArea};
use crate::tokens::{HIT_TARGET, space, text};

actions!(close_prompt, [OtherButton]);

const CONTEXT: &str = "ClosePrompt";

/// Tab inside the question moves between its two buttons, not on through the window.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", OtherButton, Some(CONTEXT)),
        KeyBinding::new("shift-tab", OtherButton, Some(CONTEXT)),
    ]);
}

/// What was asked to close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Tab(TerminalId),
    Pane(WindowId, PaneId),
    Quit,
}

pub struct ClosePrompt {
    target: Target,
    focus: FocusHandle,
    /// The keyboard is on **Close**; it starts on **Keep it open**.
    on_close: bool,
    /// Take the keyboard at the next frame.
    take_focus: Cell<bool>,
    /// It had the keyboard at the last frame.
    had_focus: Cell<bool>,
}

/// One terminal the question names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Running {
    /// A working Claude, by its terminal's number.
    Session(Option<u32>),
    /// A shell's command line, when it could be read.
    Command(Option<String>),
    /// A Ghost this Kiln directs: it has no terminal, so only quitting asks about it.
    Ghost,
}

impl Running {
    fn name(&self) -> String {
        match self {
            Self::Session(Some(n)) => format!("Session {n}"),
            Self::Session(None) => "this Session".to_owned(),
            Self::Command(Some(line)) => format!("`{line}`"),
            Self::Command(None) => "a command".to_owned(),
            Self::Ghost => "a Ghost".to_owned(),
        }
    }

    fn does(&self) -> &'static str {
        match self {
            Self::Session(_) | Self::Ghost => "is still working",
            Self::Command(_) => "still runs here",
        }
    }
}

fn capitalised(mut text: String) -> String {
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// The question about closing a tab or a pane.
pub fn close_question(running: &[Running]) -> String {
    let parts: Vec<String> = running
        .iter()
        .map(|r| format!("{} {}", r.name(), r.does()))
        .collect();
    let what = match parts.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => return String::new(),
    };
    let them = if running.len() == 1 { "it" } else { "them" };
    format!("{}. Close {them}?", capitalised(what))
}

/// The question about quitting, which counts instead of naming.
pub fn quit_question(running: &[Running]) -> String {
    let sessions = running
        .iter()
        .filter(|r| matches!(r, Running::Session(_)))
        .count();
    let ghosts = running
        .iter()
        .filter(|r| matches!(r, Running::Ghost))
        .count();
    let commands = running.len() - sessions - ghosts;
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let parts: Vec<String> = [
        count(
            sessions,
            "Session is still working",
            "Sessions are still working",
        ),
        count(commands, "command still runs", "commands still run"),
        count(ghosts, "Ghost is still working", "Ghosts are still working"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let them = if running.len() == 1 { "it" } else { "them" };
    format!("{}. Quit Kiln and end {them}?", parts.join(" and "))
}

/// The shells of `shells` that run a command, with its line, read off the UI thread.
pub(crate) fn look_for_commands(
    shells: Vec<(TerminalId, u32)>,
    cx: &App,
) -> Task<Vec<(TerminalId, Option<String>)>> {
    cx.background_executor().spawn(async move {
        let pids: Vec<u32> = shells.iter().map(|&(_, pid)| pid).collect();
        let table = ProcessTable::read(&pids);
        shells
            .into_iter()
            .filter(|&(_, pid)| !table.children(pid).is_empty())
            .map(|(id, pid)| (id, table.command_line(pid)))
            .collect()
    })
}

impl TerminalArea {
    /// The terminals of `target` that are asked about.
    ///
    /// At `Work::Command if !self.at_startup(id) => Some`: A shell still starting runs only its own
    /// startup files.
    fn running(&self, target: Target) -> Vec<(TerminalId, Running)> {
        let ids = match target {
            Target::Tab(id) => vec![id],
            Target::Pane(window, pane) => self
                .windows()
                .layout(window)
                .and_then(|l| l.pane(pane))
                .map(|p| p.tabs.iter().map(|t| t.terminal).collect())
                .unwrap_or_default(),
            Target::Quit => self.service().ids(),
        };
        ids.into_iter()
            .filter(|&id| self.service().get(id).is_some_and(|t| t.is_alive()))
            .filter_map(|id| match self.work(id, true) {
                Work::Working => Some((id, Running::Session(self.numbers().get(id)))),
                Work::Command if !self.at_startup(id) => Some((
                    id,
                    Running::Command(self.header(id).and_then(|h| h.command.clone())),
                )),
                Work::Command | Work::AgentOpen | Work::Nothing => None,
            })
            .collect()
    }

    /// The Ghosts `target` would end.
    fn asked_ghosts(&self, target: Target) -> usize {
        match target {
            Target::Quit => self.ghost_quit_work(),
            _ => 0,
        }
    }

    /// Whether closing `target` would end no work.
    fn nothing_running(&self, target: Target) -> bool {
        self.asked_ghosts(target) == 0 && self.running(target).is_empty()
    }

    pub(crate) fn at_startup(&self, id: TerminalId) -> bool {
        self.service().get(id).is_some_and(|t| t.at_startup())
    }

    /// The terminals of `target` whose shell the headers say has no child. A command younger
    /// than the last header read would look the same.
    pub(crate) fn quiet_shells(&self, target: Target) -> Vec<(TerminalId, u32)> {
        let ids = match target {
            Target::Tab(id) => vec![id],
            Target::Pane(window, pane) => self
                .windows()
                .layout(window)
                .and_then(|l| l.pane(pane))
                .map(|p| p.tabs.iter().map(|t| t.terminal).collect())
                .unwrap_or_default(),
            Target::Quit => self.service().ids(),
        };
        ids.into_iter()
            .filter(|&id| self.kind(id) == Launch::Shell && !self.at_startup(id))
            .filter(|&id| self.header(id).is_none_or(|h| !h.child))
            .filter_map(|id| Some((id, self.service().get(id)?.live_pid()?)))
            .collect()
    }

    /// Takes over closing `target` when it has to be asked about, or looked at first; false
    /// when the caller may close it now.
    ///
    /// At `if !self.checking.contains(&target)`: A repeated click or shortcut while the processes
    /// are read changes nothing.
    pub(crate) fn ask_close_running(&mut self, target: Target, cx: &mut Context<Self>) -> bool {
        if self.ask(target, cx) {
            return true;
        }
        let shells = self.quiet_shells(target);
        if shells.is_empty() {
            return false;
        }
        if !self.checking.contains(&target) {
            self.checking.push(target);
            self.check_then_close(target, shells, cx);
        }
        true
    }

    /// Reads the processes of `shells` off the UI thread, then asks about `target` or closes it.
    fn check_then_close(
        &mut self,
        target: Target,
        shells: Vec<(TerminalId, u32)>,
        cx: &mut Context<Self>,
    ) {
        let found = look_for_commands(shells, cx);
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |a, acx| {
                a.checking.retain(|t| *t != target);
                a.found_commands(found);
                if !a.ask(target, acx) {
                    a.close_now(target, acx);
                } else if target == Target::Quit {
                    acx.emit(AreaEvent::AskingToQuit);
                }
            });
        })
        .detach();
    }

    /// At `if self.ask_all_unsaved(cx)`: An edit may have begun while the processes were read.
    fn close_now(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Tab(id) => self.close_tab_now(id, cx),
            Target::Pane(window, pane) => {
                if !self.ask_unsaved_in(window, pane, cx) {
                    self.close_pane_now(window, pane, cx);
                }
            }
            Target::Quit => {
                if self.ask_all_unsaved(cx) {
                    return;
                }
                #[cfg(test)]
                {
                    self.quit_confirmed = true;
                }
                cx.defer(background::quit_now);
            }
        }
    }

    /// Puts up the question when `target` has work running; false when it has none.
    ///
    /// At `match target`: What was asked about comes to the front.
    fn ask(&mut self, target: Target, cx: &mut Context<Self>) -> bool {
        if self.nothing_running(target) {
            return false;
        }
        let running = self.running(target);
        let focus = cx.focus_handle();
        self.closing = Some(ClosePrompt {
            target,
            focus,
            on_close: false,
            take_focus: Cell::new(true),
            had_focus: Cell::new(false),
        });
        match target {
            Target::Tab(id) => {
                self.activate(id, cx);
                self.raise_window(self.windows().window_of(id), cx);
            }
            Target::Pane(..) => {
                if let Some(&(first, _)) = running.first() {
                    let shown = self
                        .windows()
                        .window_of(first)
                        .and_then(|w| self.active_terminal(w));
                    if !running.iter().any(|(id, _)| Some(*id) == shown) {
                        self.activate(first, cx);
                    }
                }
            }
            Target::Quit => self.raise_window(Some(MAIN_WINDOW), cx),
        }
        cx.notify();
        true
    }

    /// Takes the question back when the work it was about has ended. Nothing is closed, and
    /// the keyboard moves only if the question had it.
    pub(crate) fn check_closing(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = &self.closing else { return };
        let (target, had_focus) = (prompt.target, prompt.had_focus.get());
        if !self.nothing_running(target) {
            return;
        }
        if had_focus {
            self.keep_open(cx);
        } else {
            self.closing = None;
            cx.notify();
        }
    }

    /// **Keep it open**, and Esc.
    pub fn keep_open(&mut self, cx: &mut Context<Self>) {
        if self.closing.take().is_some() {
            self.focus_active(cx);
            cx.notify();
        }
    }

    /// **Close**.
    ///
    /// At `let ended = self.running(target).is_empty();`: Work that ended since the question was
    /// drawn closes nothing.
    pub fn close_anyway(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.closing.as_ref().map(|p| p.target) else {
            return;
        };
        let ended = self.nothing_running(target);
        self.closing = None;
        cx.notify();
        if ended {
            self.focus_active(cx);
            return;
        }
        self.close_now(target, cx);
    }

    pub(crate) fn asking_to_quit(&self) -> bool {
        self.closing
            .as_ref()
            .is_some_and(|p| p.target == Target::Quit)
    }

    /// Whether the question up is about terminal `id` alone or among others.
    pub(crate) fn asked_about(&self, id: TerminalId) -> bool {
        self.closing
            .as_ref()
            .is_some_and(|p| self.running(p.target).iter().any(|(t, _)| *t == id))
    }

    /// The words of the question shown in `window`, above `pane` or (`None`) above all panes.
    pub fn close_prompt_text(&self, window: WindowId, pane: Option<PaneId>) -> Option<String> {
        let target = self.closing.as_ref()?.target;
        if self.nothing_running(target) {
            return None;
        }
        let running = self.running(target);
        let shown = match (target, pane) {
            (Target::Quit, None) => window == MAIN_WINDOW,
            (Target::Quit, Some(_)) | (_, None) => false,
            (Target::Tab(_) | Target::Pane(..), Some(pane)) => {
                let (first, _) = running.first()?;
                self.windows()
                    .layout(window)
                    .and_then(|l| l.pane_of(*first))
                    == Some(pane)
            }
        };
        let ghosts = std::iter::repeat_n(Running::Ghost, self.asked_ghosts(target));
        let words: Vec<Running> = running.into_iter().map(|(_, r)| r).chain(ghosts).collect();
        shown.then(|| match target {
            Target::Quit => quit_question(&words),
            _ => close_question(&words),
        })
    }

    /// Notes, each frame of a window, whether the question has the keyboard.
    pub(crate) fn note_prompt_focus(&self, window_id: WindowId, window: &Window) {
        if let Some(prompt) = &self.closing
            && self.prompt_window(prompt.target) == Some(window_id)
        {
            prompt.had_focus.set(prompt.focus.is_focused(window));
        }
    }

    fn prompt_window(&self, target: Target) -> Option<WindowId> {
        match target {
            Target::Tab(id) => self.windows().window_of(id),
            Target::Pane(w, _) => Some(w),
            Target::Quit => Some(MAIN_WINDOW),
        }
    }

    /// The keyboard focus of a question just put up in `window_id`, for it to take, once.
    pub(crate) fn prompt_to_focus(&self, window_id: WindowId) -> Option<FocusHandle> {
        let prompt = self.closing.as_ref()?;
        let here = self.prompt_window(prompt.target) == Some(window_id);
        (here && prompt.take_focus.replace(false)).then(|| prompt.focus.clone())
    }

    fn other_button(&mut self, cx: &mut Context<Self>) {
        if let Some(prompt) = &mut self.closing {
            prompt.on_close = !prompt.on_close;
            cx.notify();
        }
    }

    fn prompt_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(prompt) = &self.closing else {
            return;
        };
        match ev.keystroke.key.as_str() {
            "left" | "right" => self.other_button(cx),
            "escape" => self.keep_open(cx),
            "enter" | "space" if prompt.on_close => self.close_anyway(cx),
            "enter" | "space" => self.keep_open(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// The banner, when this window and pane are where the question belongs.
///
/// At `let ringed = |button: Button, on: bool|`: The ring says where the keyboard is.
pub fn banner(
    area: &Entity<TerminalArea>,
    window: WindowId,
    pane: Option<PaneId>,
    cx: &App,
) -> Option<AnyElement> {
    let state = area.read(cx);
    if state.ghosts_ending() && pane.is_none() && window == MAIN_WINDOW {
        let line = div()
            .flex_none()
            .px(space::SM)
            .py(space::XS)
            .border_b_1()
            .border_color(cx.theme().warning)
            .text_size(text::SMALL)
            .child("Ending Ghosts...");
        return Some(line.into_any_element());
    }
    let message = state.close_prompt_text(window, pane)?;
    let prompt = state.closing.as_ref()?;
    let theme = cx.theme().clone();
    let ringed = |button: Button, on: bool| {
        div()
            .rounded(theme.radius)
            .border_2()
            .border_color(if on {
                theme.ring
            } else {
                gpui::transparent_black()
            })
            .child(button)
    };
    let button =
        |id: &'static str, label: &'static str| Button::new(id).small().h(HIT_TARGET).label(label);
    let (keep, close, key, tab) = (area.clone(), area.clone(), area.clone(), area.clone());
    let row =
        div()
            .id("close-prompt")
            .track_focus(&prompt.focus)
            .key_context(CONTEXT)
            .on_action(move |_: &OtherButton, _, cx| tab.update(cx, |a, acx| a.other_button(acx)))
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                key.update(cx, |a, acx| a.prompt_key(ev, acx));
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::XS)
            .px(space::SM)
            .py(space::XS)
            .border_b_1()
            .border_color(theme.warning)
            .child(div().mr(space::SM).text_size(text::SMALL).child(message))
            .child(ringed(
                button("close-keep", "Keep it open").primary().on_click(
                    move |_: &ClickEvent, _, cx| keep.update(cx, |a, acx| a.keep_open(acx)),
                ),
                !prompt.on_close,
            ))
            .child(
                ringed(
                    button("close-anyway", "Close").ghost().on_click(
                        move |_: &ClickEvent, _, cx| close.update(cx, |a, acx| a.close_anyway(acx)),
                    ),
                    prompt.on_close,
                )
                .ml(space::DESTRUCTIVE),
            );
    Some(
        div()
            .flex_none()
            .child(wipe_in(
                SharedString::from(format!("close-wipe-{}", window.0)),
                row,
            ))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked() {
        let session = Running::Session(Some(2));
        let dev = Running::Command(Some("npm run dev".to_owned()));
        assert_eq!(
            close_question(std::slice::from_ref(&session)),
            "Session 2 is still working. Close it?"
        );
        assert_eq!(
            close_question(std::slice::from_ref(&dev)),
            "`npm run dev` still runs here. Close it?"
        );
        assert_eq!(
            close_question(&[session.clone(), dev.clone()]),
            "Session 2 is still working and `npm run dev` still runs here. Close them?"
        );
        assert_eq!(
            close_question(&[Running::Command(None)]),
            "A command still runs here. Close it?"
        );
        assert_eq!(
            quit_question(&[session.clone(), Running::Session(Some(3))]),
            "2 Sessions are still working. Quit Kiln and end them?"
        );
        assert_eq!(
            quit_question(&[session, dev]),
            "1 Session is still working and 1 command still runs. Quit Kiln and end them?"
        );
    }
}
