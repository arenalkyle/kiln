//! Settings screen: edits every field of `kiln_core::Settings`.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{
    Context, Entity, EventEmitter, FontWeight, IntoElement, Render, Window, div, prelude::*, px,
};
use gpui_component::Disableable;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::InputState;
use gpui_component::scroll::ScrollableElement;
use kiln_core::validate::validate_settings;
use kiln_core::{Dirs, ReviewerCli, Settings};

use crate::background::QuitKiln;
use crate::tokens::{space, text};
use crate::ui::{error_text, paint_probe, screen};

mod sections;

use sections::REPOS;

pub enum SettingsEvent {
    Saved(Box<Settings>),
    Cancelled,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

/// The place of a row in the page, top to bottom.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Workspace,
    IdPrefix,
    Tickets,
    AgentCommand,
    Editor,
    ReviewerCli,
    ReviewerCommand,
    ReviewTimeout,
    Retention,
    FontSize,
    ScratchCards,
    Notifications,
    Scrollback,
    Power,
    IdleAlert,
    Sounds,
    Prefixes,
    AddPrefix,
    Repos,
}

struct Row {
    prefix: Entity<InputState>,
    template: Entity<InputState>,
}

pub struct SettingsView {
    dirs: Dirs,
    settings: Settings,
    workspace_path: Option<PathBuf>,
    /// Prefix of the open Workspace (read-only here).
    workspace_prefix: String,
    agent: Entity<InputState>,
    retention: Entity<InputState>,
    /// Terminal text size, changed with the minus and plus buttons.
    font_size: u32,
    reviewer_command: Entity<InputState>,
    editor_command: Entity<InputState>,
    review_timeout: Entity<InputState>,
    reviewer: ReviewerCli,
    scratch_result_cards: bool,
    tickets_enabled: bool,
    notifications: bool,
    notify_when_finished: bool,
    claude_scrollback: bool,
    keep_awake: bool,
    idle_minutes: Entity<InputState>,
    sounds: bool,
    sound_permission: bool,
    sound_idle: bool,
    sound_finished: bool,
    rows: Vec<Row>,
    no_comment_repos: Vec<PathBuf>,
    /// Folders still being looked up in git; saving waits for them.
    checking_repos: usize,
    errors: HashMap<String, String>,
    banner: Option<String>,
}

impl SettingsView {
    pub fn new(
        dirs: Dirs,
        settings: Settings,
        workspace_prefix: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let agent_value = settings.agent_command.clone();
        let days = settings.done_retention_days.to_string();
        let reviewer_command_value = settings.reviewer_command.clone().unwrap_or_default();
        let timeout_value = settings.review_timeout_secs.to_string();
        let editor_value = settings.editor_command.clone();
        let idle_value = settings.idle_alert_minutes.to_string();
        let mut view = Self {
            dirs,
            workspace_path: settings.workspace_path.clone(),
            workspace_prefix,
            agent: cx.new(|cx| InputState::new(window, cx).default_value(agent_value)),
            retention: cx.new(|cx| InputState::new(window, cx).default_value(days)),
            reviewer_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(reviewer_command_value)
                    .placeholder("Default: the built-in command of the chosen reviewer")
            }),
            editor_command: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(editor_value)
                    .placeholder("Default: the system's application for the file")
            }),
            review_timeout: cx.new(|cx| InputState::new(window, cx).default_value(timeout_value)),
            font_size: settings.terminal_font_size,
            reviewer: settings.reviewer_cli,
            scratch_result_cards: settings.scratch_result_cards,
            tickets_enabled: settings.tickets_enabled,
            notifications: settings.notifications,
            notify_when_finished: settings.notify_when_finished,
            claude_scrollback: settings.claude_scrollback,
            keep_awake: settings.keep_awake,
            idle_minutes: cx.new(|cx| InputState::new(window, cx).default_value(idle_value)),
            sounds: settings.sounds,
            sound_permission: settings.sound_permission,
            sound_idle: settings.sound_idle,
            sound_finished: settings.sound_finished,
            rows: Vec::new(),
            no_comment_repos: settings.no_comment_repos.clone(),
            checking_repos: 0,
            errors: HashMap::new(),
            banner: None,
            settings,
        };
        for p in view.settings.external_prefixes.clone() {
            view.add_row(&p.prefix, &p.url_template, window, cx);
        }
        view
    }

    /// Validate and save atomically; emits `Saved` on success, shows inline errors otherwise.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.errors.clear();
        self.banner = None;
        let mut s = self.settings.clone();

        sections::apply(self, &mut s, cx);
        for e in validate_settings(&s) {
            match e.field {
                "agent_command" | "done_retention_days" | "terminal_font_size" | REPOS => {
                    self.errors.entry(e.field.into()).or_insert(e.message);
                }
                "id_prefix" => self.banner = Some(e.to_string()),
                _ => {}
            }
        }

        if self.errors.is_empty() && self.banner.is_none() {
            match s.save_to(&self.dirs) {
                Ok(()) => cx.emit(SettingsEvent::Saved(Box::new(s))),
                Err(e) => self.banner = Some(format!("Could not save settings: {e}")),
            }
        }
        cx.notify();
    }

    fn err(&self, key: &str) -> Option<&str> {
        self.errors.get(key).map(String::as_str)
    }
}

impl Render for SettingsView {
    /// At `.when(!cfg!(target_os = "macos"), |row|`: macOS has Cmd+Q; elsewhere closing the window
    /// no longer quits.
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = div()
            .w(px(640.0))
            .flex()
            .flex_col()
            .gap(space::LG)
            .p(space::XL)
            .child(
                div()
                    .text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .children(sections::render(self, cx))
            .children(self.banner.as_deref().map(|b| error_text(b, cx)))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("save")
                            .primary()
                            .label("Save")
                            .disabled(self.checking_repos > 0)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .child(
                        Button::new("cancel")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Cancelled))),
                    )
                    .when(!cfg!(target_os = "macos"), |row| {
                        row.child(
                            Button::new("quit")
                                .ghost()
                                .ml(space::DESTRUCTIVE)
                                .label("Quit Kiln")
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(QuitKiln), cx);
                                }),
                        )
                    }),
            );

        screen(cx)
            .items_center()
            .child(
                div()
                    .id("settings-scroll")
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(form)
                    .overflow_y_scrollbar()
                    .scroll_bounce(true),
            )
            .child(paint_probe("settings"))
    }
}
