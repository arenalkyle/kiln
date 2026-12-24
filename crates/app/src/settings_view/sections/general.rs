//! The Workspace, the external editor and power.

use std::path::PathBuf;

use gpui::{App, Context, Div, PathPromptOptions, Window, div, prelude::*};
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use kiln_core::{Settings, Workspace};

use crate::settings_view::{SettingsView, Slot};
use crate::tokens::{HIT_TARGET, space};
use crate::ui::{field, value_box};

impl SettingsView {
    fn change_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Workspace".into()),
        });
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.set_workspace(path, cx));
                }
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.errors.insert(
                        "workspace_path".into(),
                        format!("No folder picker; install xdg-desktop-portal-gtk. ({e:#})"),
                    );
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    /// Use `path` as the Workspace; it must already be one.
    pub fn set_workspace(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match Workspace::open(&path) {
            Ok(ws) => {
                self.workspace_prefix = ws.prefix().to_string();
                self.workspace_path = Some(path);
                self.errors.remove("workspace_path");
            }
            Err(e) => {
                self.errors.insert(
                    "workspace_path".into(),
                    format!(
                        "{e}. To turn a folder into a Workspace, clear the path from Settings \
                         and use the first-run screen."
                    ),
                );
            }
        }
        cx.notify();
    }

    pub fn set_keep_awake(&mut self, on: bool, cx: &mut Context<Self>) {
        self.keep_awake = on;
        cx.notify();
    }
}

pub(super) fn render(view: &SettingsView, cx: &mut Context<SettingsView>) -> Vec<(Slot, Div)> {
    let ws_path = view
        .workspace_path
        .as_ref()
        .map_or("No Workspace".to_string(), |p| p.display().to_string());

    vec![
        (
            Slot::Workspace,
            field(
                "Workspace",
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(value_box(ws_path, cx)))
                    .child(
                        Button::new("change-workspace")
                            .label("Change\u{2026}")
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.change_workspace(window, cx)
                                }),
                            ),
                    ),
                None,
                view.err("workspace_path"),
                cx,
            ),
        ),
        (
            Slot::IdPrefix,
            field(
                "ID prefix",
                value_box(view.workspace_prefix.clone(), cx),
                Some(
                    "Read-only. The prefix lives in the Workspace's .kiln/config.toml; \
                 changing it would not renumber existing Tickets.",
                ),
                None,
                cx,
            ),
        ),
        (
            Slot::Editor,
            field(
                "External editor command",
                Input::new(&view.editor_command),
                Some(
                    "Used by \"Open in external editor\", e.g. code -w. {path} is the file; without it the path goes last.",
                ),
                None,
                cx,
            ),
        ),
        (
            Slot::Power,
            field(
                "Power",
                Checkbox::new("keep-awake")
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label("Keep the computer awake while Claude works")
                    .checked(view.keep_awake)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.set_keep_awake(*checked, cx);
                    })),
                Some("The screen may still turn off."),
                None,
                cx,
            ),
        ),
    ]
}

pub(super) fn apply(view: &mut SettingsView, s: &mut Settings, cx: &App) {
    if view.workspace_path.is_none() {
        view.errors
            .insert("workspace_path".into(), "Choose a Workspace".into());
    }
    s.workspace_path = view.workspace_path.clone();
    s.keep_awake = view.keep_awake;
    s.editor_command = view.editor_command.read(cx).value().trim().to_string();
}
