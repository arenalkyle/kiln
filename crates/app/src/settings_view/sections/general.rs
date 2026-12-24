//! The Workspace, the external editor and power.

use std::path::PathBuf;

use gpui::{App, Context, Div, PathPromptOptions, SharedString, Window, div, prelude::*};
use gpui_component::Selectable;
use gpui_component::button::Button;
use gpui_component::input::Input;
use kiln_core::settings::ThemeChoice;
use kiln_core::{Settings, Workspace};

use crate::settings_view::registry::{Control, Errors, Part, Section, Setting};
use crate::settings_view::{SettingsView, switch};
use crate::ui::value_box;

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

    pub fn set_theme(&mut self, theme: ThemeChoice, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }
}

fn draw_theme(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    [
        (ThemeChoice::System, "System"),
        (ThemeChoice::Light, "Light"),
        (ThemeChoice::Dark, "Dark"),
    ]
    .into_iter()
    .fold(div().flex().gap_2(), |row, (value, label)| {
        row.child(
            Button::new(SharedString::from(format!("theme-{label}")))
                .label(label)
                .selected(view.theme == value)
                .on_click(cx.listener(move |this, _, _, cx| this.set_theme(value, cx))),
        )
    })
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "General",
    rows: &[
        Setting {
            key: "workspace_path",
            name: "Workspace",
            description: "The folder of your Tickets, scripts and notes.",
            default: "None",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: draw_workspace,
                store: store_workspace,
                reset: None,
            }),
        },
        Setting {
            key: "id_prefix",
            name: "ID prefix",
            description: "Read-only. The prefix lives in the Workspace's .kiln/config.toml; \
                          changing it would not renumber existing Tickets.",
            default: "kiln",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: |view, _, cx| div().child(value_box(view.workspace_prefix.clone(), cx)),
                store: |_, _, _, _| {},
                reset: None,
            }),
        },
        Setting {
            key: "theme",
            name: "Theme",
            description: "The colours of the window, from when you save. System follows your \
                          system. Terminals stay dark.",
            default: "System",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: draw_theme,
                store: |view, s, _, _| s.theme = view.theme,
                reset: Some(|view, s, _, cx| view.set_theme(s.theme, cx)),
            }),
        },
        Setting {
            key: "editor_command",
            name: "External editor command",
            description: "Used by \"Open in external editor\", e.g. code -w. {path} is the file; \
                          without it the path goes last.",
            default: "The system's application",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: |view, _, _| div().child(Input::new(&view.editor_command)),
                store: |view, s, _, cx| {
                    s.editor_command = view.editor_command.read(cx).value().trim().to_string();
                },
                reset: Some(|view, s, window, cx| {
                    let value = s.editor_command.clone();
                    view.editor_command
                        .update(cx, |i, cx| i.set_value(value, window, cx));
                }),
            }),
        },
        Setting {
            key: "keep_awake",
            name: "Keep the computer awake while Claude works",
            description: "The screen may still turn off.",
            default: "On",
            changes: Part::Text,
            control: Some(Control {
                labelled: true,
                draw: |view, row, cx| {
                    switch(row, view.keep_awake, true, cx, SettingsView::set_keep_awake)
                },
                store: |view, s, _, _| s.keep_awake = view.keep_awake,
                reset: Some(|view, s, _, cx| view.set_keep_awake(s.keep_awake, cx)),
            }),
        },
    ],
};

fn draw_workspace(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let ws_path = view
        .workspace_path
        .as_ref()
        .map_or("No Workspace".to_string(), |p| p.display().to_string());
    div()
        .flex()
        .gap_2()
        .child(div().flex_1().min_w_0().child(value_box(ws_path, cx)))
        .child(
            Button::new("change-workspace")
                .label("Change\u{2026}")
                .on_click(cx.listener(|this, _, window, cx| this.change_workspace(window, cx))),
        )
}

fn store_workspace(view: &SettingsView, s: &mut Settings, errors: &mut Errors, _: &App) {
    if view.workspace_path.is_none() {
        errors.insert("workspace_path".into(), "Choose a Workspace".into());
    }
    s.workspace_path = view.workspace_path.clone();
}
