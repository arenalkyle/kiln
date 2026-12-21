//! Root view: owns Settings and the open Workspace and switches between screens.

use gpui::{
    Context, Entity, FocusHandle, Focusable, IntoElement, Render, Subscription, Window, actions,
    div, prelude::*,
};
use gpui_component::ActiveTheme;
use gpui_component::button::Button;
use kiln_core::{Dirs, Settings, Workspace};

use crate::first_run::{FirstRunView, Opened};
use crate::settings_view::{SettingsEvent, SettingsView};
use crate::ui::{paint_probe, screen, value_box};

actions!(kiln, [OpenSettings]);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScreenKind {
    FirstRun,
    Main,
    Settings,
}

pub struct AppView {
    dirs: Dirs,
    settings: Settings,
    workspace: Option<Workspace>,
    screen: ScreenKind,
    first_run: Entity<FirstRunView>,
    settings_view: Option<Entity<SettingsView>>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl AppView {
    pub fn new(dirs: Dirs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (settings, mut notice) = match Settings::load_from(&dirs) {
            Ok(s) => (s, None),
            Err(e) => (
                Settings::default(),
                Some(format!("Could not read settings: {e}")),
            ),
        };
        let mut workspace = None;
        if let Some(path) = &settings.workspace_path {
            match Workspace::open(path) {
                Ok(ws) => workspace = Some(ws),
                Err(e) => {
                    notice = Some(format!(
                        "The saved Workspace ({}) could not be opened: {e}",
                        path.display()
                    ));
                }
            }
        }
        let first_run = cx.new(|cx| FirstRunView::new(&settings.id_prefix, notice, window, cx));
        let sub = cx.subscribe_in(&first_run, window, |this, _, ev: &Opened, window, cx| {
            this.workspace_opened(ev.0.clone(), window, cx);
        });
        let screen = if workspace.is_some() {
            ScreenKind::Main
        } else {
            ScreenKind::FirstRun
        };
        Self {
            dirs,
            settings,
            workspace,
            screen,
            first_run,
            settings_view: None,
            focus: cx.focus_handle(),
            _subs: vec![sub],
        }
    }

    pub fn screen(&self) -> ScreenKind {
        self.screen
    }

    pub fn workspace(&self) -> Option<&Workspace> {
        self.workspace.as_ref()
    }

    pub fn settings_view(&self) -> Option<&Entity<SettingsView>> {
        self.settings_view.as_ref()
    }

    /// Make `ws` the current Workspace: save its path to Settings and show the main screen.
    pub fn workspace_opened(&mut self, ws: Workspace, _: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.settings.clone();
        next.workspace_path = Some(ws.root().to_path_buf());
        next.id_prefix = ws.prefix().to_string();
        if let Err(e) = next.save_to(&self.dirs) {
            let msg = format!("Could not save settings: {e}");
            self.first_run.update(cx, |v, cx| v.set_error(msg, cx));
            return;
        }
        self.settings = next;
        self.workspace = Some(ws);
        self.screen = ScreenKind::Main;
        cx.notify();
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ws) = &self.workspace else { return };
        if self.screen == ScreenKind::Settings {
            return;
        }
        let (dirs, settings, prefix) = (
            self.dirs.clone(),
            self.settings.clone(),
            ws.prefix().to_string(),
        );
        let view = cx.new(|cx| SettingsView::new(dirs, settings, prefix, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this, _, ev: &SettingsEvent, _, cx| match ev {
                SettingsEvent::Saved(s) => this.settings_saved((**s).clone(), cx),
                SettingsEvent::Cancelled => this.close_settings(cx),
            },
        );
        // Keep only the first subscription (first-run); replace any settings one.
        self._subs.truncate(1);
        self._subs.push(sub);
        self.settings_view = Some(view);
        self.screen = ScreenKind::Settings;
        cx.notify();
    }

    fn settings_saved(&mut self, saved: Settings, cx: &mut Context<Self>) {
        // Re-open the Workspace when the path changed; fall back to the old one on failure.
        if self.workspace.as_ref().map(Workspace::root) != saved.workspace_path.as_deref()
            && let Some(path) = &saved.workspace_path
            && let Ok(ws) = Workspace::open(path)
        {
            self.workspace = Some(ws);
        }
        self.settings = saved;
        self.close_settings(cx);
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_view = None;
        self._subs.truncate(1);
        self.screen = ScreenKind::Main;
        cx.notify();
    }
}

impl Focusable for AppView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.screen == ScreenKind::FirstRun && !self.focus.contains_focused(window, cx) {
            // Let first-run inputs take focus themselves; only claim it when nothing has it.
            if window.focused(cx).is_none() {
                window.focus(&self.focus, cx);
            }
        }
        let body = match self.screen {
            ScreenKind::FirstRun => div().size_full().child(self.first_run.clone()),
            ScreenKind::Settings => {
                let mut d = div().size_full();
                if let Some(v) = &self.settings_view {
                    d = d.child(v.clone());
                }
                d
            }
            ScreenKind::Main => {
                let path = self
                    .workspace
                    .as_ref()
                    .map_or(String::new(), |w| w.root().display().to_string());
                let prefix = self
                    .workspace
                    .as_ref()
                    .map_or(String::new(), |w| w.prefix().to_string());
                screen(cx)
                    .gap_3()
                    .p_6()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xl().child("Kiln"))
                            .child(Button::new("open-settings").label("Settings").on_click(
                                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                            )),
                    )
                    .child(value_box(path, cx))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("ID prefix: {prefix}")),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Tickets and terminals arrive in later phases."),
                    )
                    .child(paint_probe("main"))
            }
        };
        div()
            .id("kiln-root")
            .key_context("KilnApp")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .size_full()
            .child(body)
    }
}
