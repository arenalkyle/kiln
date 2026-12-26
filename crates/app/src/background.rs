//! Kiln without a window (ADR-0016). Closing the main window while a terminal is not
//! [`Work::Nothing`] closes every window and keeps the [`TerminalArea`], with its polls, in a
//! GPUI global until a window is asked for again. **Quit** ends everything.

use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext, DisplayId, Entity, Global, KeyBinding, QuitMode, Task,
    WeakEntity, Window, WindowBounds, WindowHandle, WindowOptions, actions,
};
use gpui_component::{Root, Theme, TitleBar};
use kiln_core::Dirs;
use kiln_core::work::Work;

use crate::app::AppView;
use crate::close_prompt::{Target, look_for_commands};
use crate::notifier::{Desktop, Notice};
use crate::terminal_area::{QUIT_WAIT, TerminalArea};
use crate::{ui, window_state};

actions!(kiln, [QuitKiln]);

const LOOK: Duration = Duration::from_millis(100);

/// Closing no longer quits, so this does.
pub const QUIT_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-q"
} else {
    "ctrl-shift-alt-q"
};

#[derive(Default)]
struct Background {
    /// The main window and its view, as last opened.
    front: Option<(AnyWindowHandle, WeakEntity<AppView>)>,
    dirs: Option<Dirs>,
    /// The terminals, while there is no window.
    area: Option<Entity<TerminalArea>>,
    opening: bool,
    directs: Option<WeakEntity<TerminalArea>>,
    /// A second start can reach this Kiln, so it may go on without a window.
    reachable: bool,
    #[cfg(test)]
    quit: bool,
}

impl Global for Background {}

/// At `set_reachable(cfg!(test), cx);`: Tests have no instance channel and act as if they had one.
///
/// At `cx.set_quit_mode(QuitMode::Explicit);`: Otherwise the last window to close would end every
/// terminal.
///
/// At `cx.on_action(|_: &QuitKiln, cx| cx.defer(quit));`: Deferred: the window that sent it is
/// still being updated.
///
/// At `cx.on_window_closed(|cx, _|`: A window that went without asking, with nothing kept: nothing
/// would ever end Kiln.
pub fn init(cx: &mut App) {
    set_reachable(cfg!(test), cx);
    cx.set_quit_mode(QuitMode::Explicit);
    cx.bind_keys([KeyBinding::new(QUIT_KEY, QuitKiln, None)]);
    cx.on_action(|_: &QuitKiln, cx| cx.defer(quit));
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() && cx.global::<Background>().area.is_none() {
            cx.quit();
        }
    })
    .detach();
}

pub(crate) fn watch_ghosts(area: WeakEntity<TerminalArea>, cx: &mut App) {
    cx.default_global::<Background>().directs = Some(area);
}

fn directing(cx: &mut App) -> Option<Entity<TerminalArea>> {
    let background = cx.default_global::<Background>();
    background.directs.as_ref().and_then(WeakEntity::upgrade)
}

pub fn set_reachable(reachable: bool, cx: &mut App) {
    cx.default_global::<Background>().reachable = reachable;
}

/// Without a way back a windowless Kiln could not be seen or quit. macOS has the Dock icon.
fn may_hide(cx: &App) -> bool {
    cfg!(target_os = "macos") || cx.global::<Background>().reachable
}

/// A new app view: the window to bring forward from now on.
pub fn register(dirs: Dirs, window: &mut Window, view: WeakEntity<AppView>, cx: &mut App) {
    let closing = view.clone();
    window.on_window_should_close(cx, move |window, cx| {
        closing
            .update(cx, |v, cx| v.close_main(window, cx))
            .unwrap_or(true)
    });
    let background = cx.default_global::<Background>();
    background.front = Some((window.window_handle(), view));
    background.dirs = Some(dirs);
}

/// The terminals that went on without a window, for the view of the new one.
pub fn take_area(cx: &mut App) -> Option<Entity<TerminalArea>> {
    cx.default_global::<Background>().area.take()
}

pub fn keep_area(area: Entity<TerminalArea>, cx: &mut App) {
    let background = cx.default_global::<Background>();
    background.front = None;
    background.area = Some(area);
}

/// At `..TitleBar::window_options()`: Kiln draws its own title bar (`AppView`).
pub fn open_main_window(
    dirs: Dirs,
    bounds: WindowBounds,
    display_id: Option<DisplayId>,
    opened: impl FnOnce(Entity<AppView>, &mut Window, &mut App) + 'static,
    cx: &mut App,
) -> Task<gpui::Result<WindowHandle<Root>>> {
    cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            display_id,
            app_id: Some(ui::APP_ID.to_owned()),
            icon: ui::window_icon(),
            ..TitleBar::window_options()
        },
        move |window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
            let view = cx.new(|cx| AppView::new(dirs, window, cx));
            opened(view.clone(), window, cx);
            cx.new(|cx| Root::new(view, window, cx))
        },
    )
}

/// Brings the main window to the front, opening it again if it was closed. False when there
/// is no window to be had. Never call it while a window or the terminal area is being updated.
pub fn show(cx: &mut App) -> Task<bool> {
    if let Some((window, _)) = cx.default_global::<Background>().front.clone()
        && window
            .update(cx, |_, window, cx| {
                window.activate_window();
                cx.activate(true);
            })
            .is_ok()
    {
        return Task::ready(true);
    }
    let background = cx.default_global::<Background>();
    if background.opening {
        return Task::ready(true);
    }
    let Some(dirs) = background.dirs.clone() else {
        return Task::ready(false);
    };
    background.opening = true;
    let (bounds, display_id) = window_state::restore(&dirs, cx);
    let opened = open_main_window(dirs, bounds, display_id, |_, _, _| {}, cx);
    cx.spawn(async move |cx| {
        let opened = opened.await;
        cx.update(|cx| {
            cx.default_global::<Background>().opening = false;
            match opened {
                Ok(window) => window
                    .update(cx, |_, window, cx| {
                        window.activate_window();
                        cx.activate(true);
                    })
                    .is_ok(),
                Err(e) => {
                    eprintln!("kiln: {e:#}");
                    false
                }
            }
        })
    })
}

/// The Quit action: ends everything, after asking about what is unsaved or still works.
///
/// At `let shown = show(cx);`: The questions need a window.
pub fn quit(cx: &mut App) {
    if directing(cx).is_some_and(|a| a.read(cx).ghosts_ending()) {
        return end_kiln(cx);
    }
    let background = cx.default_global::<Background>();
    let front = background.front.clone();
    let hidden = background.area.is_some();
    if let Some((window, view)) = front {
        let asked = window.update(cx, |_, window, cx| {
            let _ = view.update(cx, |v, cx| {
                if v.confirm_quit(cx) {
                    quit_now(cx);
                } else if v.terminals().is_some_and(|a| a.read(cx).asking_to_quit()) {
                    window.activate_window();
                }
            });
        });
        if asked.is_ok() {
            return;
        }
    }
    if !hidden {
        return quit_now(cx);
    }
    let shown = show(cx);
    cx.spawn(async move |cx| {
        if shown.await {
            cx.update(quit);
        }
    })
    .detach();
}

pub fn quit_now(cx: &mut App) {
    let Some(area) = directing(cx) else {
        return end_kiln(cx);
    };
    if area.read(cx).ghosts_ending() {
        return;
    }
    if !area.update(cx, |a, cx| a.begin_ghost_shutdown(cx)) {
        return end_kiln(cx);
    }
    cx.spawn(async move |cx| {
        for _ in 0..QUIT_WAIT.as_millis() / LOOK.as_millis() {
            cx.background_executor().timer(LOOK).await;
            if cx.update(|cx| area.read(cx).ghosts_ended()) {
                break;
            }
        }
        cx.update(end_kiln);
    })
    .detach();
}

fn end_kiln(cx: &mut App) {
    if let Some(area) = directing(cx) {
        area.update(cx, |a, _| a.abandon_ghosts());
    }
    #[cfg(test)]
    {
        cx.default_global::<Background>().quit = true;
    }
    kiln_core::process_trees::end_all();
    cx.quit();
}

/// Tests only: the main window and its view, while there is one.
#[cfg(test)]
pub fn front(cx: &mut App) -> Option<(AnyWindowHandle, Entity<AppView>)> {
    let (window, view) = cx.default_global::<Background>().front.clone()?;
    let open = cx.windows().contains(&window);
    Some((window, view.upgrade().filter(|_| open)?))
}

/// Tests only: whether Kiln quit by itself or by [`quit`] without a question.
#[cfg(test)]
pub fn has_quit(cx: &App) -> bool {
    cx.try_global::<Background>().is_some_and(|b| b.quit)
}

/// What the notification says on closing, with `count` terminals kept.
fn kept_message(count: usize) -> (String, String) {
    if count == 1 {
        (
            "1 Session keeps running".into(),
            "Start Kiln to see it.".into(),
        )
    } else {
        (
            format!("{count} Sessions keep running"),
            "Start Kiln to see them.".into(),
        )
    }
}

impl AppView {
    /// The main window is asked to close. True when it may go now: Kiln quits, or goes on
    /// without it.
    ///
    /// At `if !may_hide(cx)`: Closing quits then, and asks as Quit does.
    ///
    /// At `if !std::mem::replace(&mut self.closing_window, …`: A command younger than the last
    /// header read looks like none.
    pub fn close_main(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> bool {
        let Some(area) = self.terminals().cloned() else {
            quit_now(cx);
            return true;
        };
        if !may_hide(cx) {
            if area.read(cx).ghosts_ending() {
                end_kiln(cx);
                return true;
            }
            let quit = self.confirm_quit(cx);
            if quit {
                quit_now(cx);
            }
            return quit && !area.read(cx).ghosts_ending();
        }
        if area.read(cx).ghosts_ending() {
            return false;
        }
        if area.update(cx, |a, cx| a.ask_all_unsaved(cx)) {
            self.show_main(cx);
            return false;
        }
        if area.read(cx).kept_count() > 0 {
            self.hide(window, cx);
            return true;
        }
        let shells = area.read(cx).quiet_shells(Target::Quit);
        if shells.is_empty() {
            quit_now(cx);
            return !area.read(cx).ghosts_ending();
        }
        if !std::mem::replace(&mut self.closing_window, true) {
            let found = look_for_commands(shells, cx);
            cx.spawn_in(window, async move |this, cx| {
                let found = found.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.closing_window = false;
                    area.update(cx, |a, _| a.found_commands(found));
                    if area.update(cx, |a, cx| a.ask_all_unsaved(cx)) {
                        this.show_main(cx);
                    } else if area.read(cx).kept_count() > 0 {
                        this.hide(window, cx);
                        window.remove_window();
                    } else {
                        quit_now(cx);
                    }
                });
            })
            .detach();
        }
        false
    }
}

impl TerminalArea {
    /// The terminals that closing the window keeps: all that are not [`Work::Nothing`]. A shell
    /// still starting counts as that.
    ///
    /// At `.filter(|&id| match self.work(id, false)`: Whether it works or idles does not matter
    /// here, so stale hooks do not either.
    pub(crate) fn kept_count(&self) -> usize {
        self.service()
            .ids()
            .into_iter()
            .filter(|&id| self.service().get(id).is_some_and(|t| t.is_alive()))
            .filter(|&id| match self.work(id, false) {
                Work::Nothing => false,
                Work::Command => !self.at_startup(id),
                Work::Working | Work::AgentOpen => true,
            })
            .count()
            + self.ghost_quit_work()
    }

    /// Said once, on closing. The window had the focus, so only the settings hold it back.
    pub(crate) fn announce_background(&self, cx: &App) {
        if !self.settings().is_some_and(|s| s.notifications && !s.muted) {
            return;
        }
        let Some(desktop) = cx.try_global::<Desktop>() else {
            return;
        };
        let (title, body) = kept_message(self.kept_count());
        let notice = Notice {
            terminal: None,
            title,
            body,
            silent: false,
        };
        desktop.0.clone().show(notice, self.clicked().clone());
    }

    /// Without a window: quits once nothing is left running.
    pub(crate) fn check_background(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.hidden() || self.looking_to_quit || self.kept_count() > 0 {
            return;
        }
        let shells = self.quiet_shells(Target::Quit);
        if shells.is_empty() {
            return cx.defer(quit_now);
        }
        self.looking_to_quit = true;
        let found = look_for_commands(shells, cx);
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |a, cx| {
                a.looking_to_quit = false;
                a.found_commands(found);
                if a.hidden() && a.kept_count() == 0 {
                    cx.defer(quit_now);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_counts_what_keeps_running() {
        assert_eq!(kept_message(1).0, "1 Session keeps running");
        assert_eq!(
            kept_message(2),
            (
                "2 Sessions keep running".into(),
                "Start Kiln to see them.".into()
            )
        );
    }
}
