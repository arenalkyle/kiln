//! Settings screen: edits every field of `kiln_core::Settings`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    Context, Div, Entity, EventEmitter, FontWeight, IntoElement, PathPromptOptions, Render,
    SharedString, Window, div, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{Disableable, Selectable};
use kiln_core::git::repo_info;
use kiln_core::primer::comment_repos_left_out;
use kiln_core::settings::{TERMINAL_FONT_SIZE_MAX, TERMINAL_FONT_SIZE_MIN};
use kiln_core::validate::{
    MAX_NO_COMMENT_REPOS, check_external_prefixes, parse_retention_days, validate_settings,
};
use kiln_core::{Dirs, ExternalPrefix, ReviewerCli, Settings, Workspace};

use crate::background::QuitKiln;
use crate::sound::{self, Sound};
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::{error_text, field, paint_probe, screen, value_box};

pub enum SettingsEvent {
    Saved(Box<Settings>),
    Cancelled,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

/// The settings key of the no-code-comments list, and of its error.
const REPOS: &str = "no_comment_repos";

/// The main checkout of the repository holding `folder`, or why there is none.
fn main_checkout_of(folder: &Path) -> Result<PathBuf, String> {
    match repo_info(folder) {
        Ok(Some(info)) => Ok(info.main_checkout()),
        Ok(None) => Err(format!(
            "{} is not inside a git repository",
            folder.display()
        )),
        Err(e) => Err(format!("Could not ask git: {e}")),
    }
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

    pub fn set_scratch_result_cards(&mut self, on: bool, cx: &mut Context<Self>) {
        self.scratch_result_cards = on;
        cx.notify();
    }

    pub fn set_tickets_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.tickets_enabled = on;
        cx.notify();
    }

    pub fn set_notifications(&mut self, on: bool, when_finished: bool, cx: &mut Context<Self>) {
        self.notifications = on;
        self.notify_when_finished = when_finished;
        cx.notify();
    }

    pub fn set_claude_scrollback(&mut self, on: bool, cx: &mut Context<Self>) {
        self.claude_scrollback = on;
        cx.notify();
    }

    pub fn set_keep_awake(&mut self, on: bool, cx: &mut Context<Self>) {
        self.keep_awake = on;
        cx.notify();
    }

    pub fn set_sound(&mut self, sound: Option<Sound>, on: bool, cx: &mut Context<Self>) {
        *match sound {
            None => &mut self.sounds,
            Some(Sound::Permission) => &mut self.sound_permission,
            Some(Sound::Idle) => &mut self.sound_idle,
            Some(Sound::Finished) => &mut self.sound_finished,
        } = on;
        cx.notify();
    }

    #[cfg(test)]
    pub fn set_idle_minutes(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.to_string();
        self.idle_minutes
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    /// One sound's switch and its test button.
    fn sound_row(&self, sound: Sound, label: &'static str, cx: &mut Context<Self>) -> Div {
        let on = match sound {
            Sound::Permission => self.sound_permission,
            Sound::Idle => self.sound_idle,
            Sound::Finished => self.sound_finished,
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                Checkbox::new(SharedString::from(format!("sound-{}", sound.name())))
                    .min_h(HIT_TARGET)
                    .py(space::XS)
                    .label(label)
                    .checked(self.sounds && on)
                    .disabled(!self.sounds)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.set_sound(Some(sound), *checked, cx);
                    })),
            )
            .child(
                Button::new(SharedString::from(format!("play-{}", sound.name())))
                    .ghost()
                    .h(HIT_TARGET)
                    .label("Play")
                    .on_click(move |_, _, cx| sound::play(sound, cx)),
            )
    }

    pub fn set_agent_command(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.to_string();
        self.agent
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    pub fn add_row(
        &mut self,
        prefix: &str,
        template: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (p, t) = (prefix.to_string(), template.to_string());
        self.rows.push(Row {
            prefix: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(p)
                    .placeholder("UX")
            }),
            template: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(t)
                    .placeholder("https://linear.app/acme/issue/{id}")
            }),
        });
        cx.notify();
    }

    fn remove_row(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.rows.len() {
            self.rows.remove(i);
        }
        self.errors.clear();
        cx.notify();
    }

    fn pick_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add repository".into()),
        });
        cx.spawn_in(window, async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.add_repo(path, cx));
                }
            }
            Ok(Err(e)) => {
                let _ = this.update(cx, |this, cx| {
                    this.repo_error(format!(
                        "No folder picker; install xdg-desktop-portal-gtk. ({e:#})"
                    ));
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    /// Lists the main checkout of the repository holding `folder`, asking git off the UI thread.
    pub fn add_repo(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.errors.remove(REPOS);
        self.checking_repos += 1;
        let lookup = cx.background_spawn(async move { main_checkout_of(&folder) });
        cx.spawn(async move |this, cx| {
            let found = lookup.await;
            let _ = this.update(cx, |this, cx| {
                this.checking_repos -= 1;
                match found {
                    Ok(repo) => this.list_repo(repo),
                    Err(reason) => this.repo_error(reason),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list_repo(&mut self, repo: PathBuf) {
        if self.no_comment_repos.contains(&repo) {
            self.repo_error(format!("{} is already listed", repo.display()));
        } else if self.no_comment_repos.len() >= MAX_NO_COMMENT_REPOS {
            self.repo_error(format!("At most {MAX_NO_COMMENT_REPOS} repositories"));
        } else {
            self.no_comment_repos.push(repo);
        }
    }

    fn repo_error(&mut self, message: String) {
        self.errors.insert(REPOS.into(), message);
    }

    pub fn remove_repo(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.no_comment_repos.len() {
            self.no_comment_repos.remove(i);
        }
        self.errors.remove(REPOS);
        cx.notify();
    }

    #[cfg(test)]
    pub fn repos(&self) -> (&[PathBuf], Option<&str>, bool) {
        (
            &self.no_comment_repos,
            self.err(REPOS),
            self.checking_repos == 0,
        )
    }

    fn repos_field(&self, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_2();
        for (i, repo) in self.no_comment_repos.iter().enumerate() {
            list = list.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(value_box(repo.display().to_string(), cx)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("remove-repo-{i}")))
                            .ghost()
                            .ml(space::DESTRUCTIVE)
                            .label("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_repo(i, cx))),
                    ),
            );
        }
        let left_out = comment_repos_left_out(&self.no_comment_repos);
        if left_out > 0 {
            list = list.child(error_text(
                &format!(
                    "These paths are too long to tell agents all of them: the last {left_out} \
                     would only be counted. List fewer repositories."
                ),
                cx,
            ));
        }
        list = list.child(
            div().child(
                Button::new("add-repo")
                    .label("Add repository\u{2026}")
                    .disabled(self.checking_repos > 0)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_repo(window, cx))),
            ),
        );
        field(
            "No code comments",
            list,
            Some(
                "Agents are told not to write code comments there. Nothing is removed from \
                 existing code. Applies to Sessions started from now on.",
            ),
            self.err(REPOS),
            cx,
        )
    }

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

    /// Validate and save atomically; emits `Saved` on success, shows inline errors otherwise.
    ///
    /// At `s.terminal_font_size = self.font_size;`: Out of range only when the file held one:
    /// validate_settings below reports it.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.errors.clear();
        self.banner = None;
        let mut s = self.settings.clone();

        if self.workspace_path.is_none() {
            self.errors
                .insert("workspace_path".into(), "Choose a Workspace".into());
        }
        s.workspace_path = self.workspace_path.clone();
        s.agent_command = self.agent.read(cx).value().trim().to_string();
        s.reviewer_cli = self.reviewer;
        let command = self.reviewer_command.read(cx).value().trim().to_string();
        s.reviewer_command = (!command.is_empty()).then_some(command);
        match self.review_timeout.read(cx).value().trim().parse::<u64>() {
            Ok(n) if n >= 1 => s.review_timeout_secs = n,
            _ => {
                self.errors.insert(
                    "review_timeout_secs".into(),
                    "Enter a whole number of seconds, 1 or more".into(),
                );
            }
        }
        s.scratch_result_cards = self.scratch_result_cards;
        s.tickets_enabled = self.tickets_enabled;
        s.notifications = self.notifications;
        s.notify_when_finished = self.notify_when_finished;
        s.claude_scrollback = self.claude_scrollback;
        s.keep_awake = self.keep_awake;
        s.sounds = self.sounds;
        s.sound_permission = self.sound_permission;
        s.sound_idle = self.sound_idle;
        s.sound_finished = self.sound_finished;
        match self.idle_minutes.read(cx).value().trim().parse::<u32>() {
            Ok(n) => s.idle_alert_minutes = n,
            Err(_) => {
                self.errors.insert(
                    "idle_alert_minutes".into(),
                    "Enter a whole number of minutes, 0 to turn it off".into(),
                );
            }
        }
        s.editor_command = self.editor_command.read(cx).value().trim().to_string();
        match parse_retention_days(&self.retention.read(cx).value()) {
            Ok(n) => s.done_retention_days = n,
            Err(e) => {
                self.errors.insert(e.field.into(), e.message);
            }
        }
        s.terminal_font_size = self.font_size;
        let rows: Vec<ExternalPrefix> = self
            .rows
            .iter()
            .map(|r| ExternalPrefix {
                prefix: r.prefix.read(cx).value().trim().to_string(),
                url_template: r.template.read(cx).value().trim().to_string(),
            })
            .collect();
        let blank: Vec<bool> = rows
            .iter()
            .map(|r| r.prefix.is_empty() && r.url_template.is_empty())
            .collect();
        let kept: Vec<(usize, ExternalPrefix)> = rows
            .into_iter()
            .enumerate()
            .filter(|(i, _)| !blank[*i])
            .collect();
        let kept_rows: Vec<ExternalPrefix> = kept.iter().map(|(_, r)| r.clone()).collect();
        for (k, e) in check_external_prefixes(&kept_rows) {
            let i = kept[k].0;
            let key = if e.field == "external_prefix" {
                format!("prefix:{i}")
            } else {
                format!("url:{i}")
            };
            self.errors.insert(key, e.message);
        }
        s.external_prefixes = kept_rows;
        s.no_comment_repos = self.no_comment_repos.clone();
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

    fn step_font_size(&mut self, delta: i32, cx: &mut Context<Self>) {
        let next = (self.font_size as i32 + delta)
            .clamp(TERMINAL_FONT_SIZE_MIN as i32, TERMINAL_FONT_SIZE_MAX as i32);
        self.font_size = next as u32;
        self.errors.remove("terminal_font_size");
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
        let ws_path = self
            .workspace_path
            .as_ref()
            .map_or("No Workspace".to_string(), |p| p.display().to_string());

        let reviewer_btns = [
            (ReviewerCli::Codex, "codex"),
            (ReviewerCli::Copilot, "copilot"),
            (ReviewerCli::None, "none"),
        ]
        .into_iter()
        .fold(div().flex().gap_2(), |row, (value, label)| {
            row.child(
                Button::new(SharedString::from(format!("reviewer-{label}")))
                    .label(label)
                    .selected(self.reviewer == value)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reviewer = value;
                        cx.notify();
                    })),
            )
        });

        let mut rows = div().flex().flex_col().gap_2();
        for (i, row) in self.rows.iter().enumerate() {
            let mut r = div().flex().flex_col().gap_1().child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(px(110.0)).child(Input::new(&row.prefix)))
                    .child(div().flex_1().child(Input::new(&row.template)))
                    .child(
                        Button::new(SharedString::from(format!("remove-{i}")))
                            .ghost()
                            .ml(space::DESTRUCTIVE)
                            .label("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_row(i, cx))),
                    ),
            );
            for key in [format!("prefix:{i}"), format!("url:{i}")] {
                if let Some(e) = self.err(&key) {
                    r = r.child(error_text(e, cx));
                }
            }
            rows = rows.child(r);
        }

        let form =
            div()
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
                .child(field(
                    "Workspace",
                    div()
                        .flex()
                        .gap_2()
                        .child(div().flex_1().child(value_box(ws_path, cx)))
                        .child(
                            Button::new("change-workspace")
                                .label("Change\u{2026}")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.change_workspace(window, cx)
                                })),
                        ),
                    None,
                    self.err("workspace_path"),
                    cx,
                ))
                .child(field(
                    "ID prefix",
                    value_box(self.workspace_prefix.clone(), cx),
                    Some(
                        "Read-only. The prefix lives in the Workspace's .kiln/config.toml; \
                     changing it would not renumber existing Tickets.",
                    ),
                    None,
                    cx,
                ))
                .child(field(
                    "Tickets",
                    Checkbox::new("tickets-enabled")
                        .min_h(HIT_TARGET)
                        .py(space::XS)
                        .label("Show Tickets")
                        .checked(self.tickets_enabled)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_tickets_enabled(*checked, cx);
                        })),
                    Some("Adds the Ticket sidebar, Ticket chips and cards and Working Docs. Ticket files are kept either way."),
                    None,
                    cx,
                ))
                .child(field(
                    "Agent command",
                    Input::new(&self.agent),
                    Some("Command Kiln runs in a terminal for each Session."),
                    self.err("agent_command"),
                    cx,
                ))
                .child(field(
                    "External editor command",
                    Input::new(&self.editor_command),
                    Some("Used by \"Open in external editor\", e.g. code -w. {path} is the file; without it the path goes last."),
                    None,
                    cx,
                ))
                .child(field("Reviewer CLI", reviewer_btns, None, None, cx))
                .child(field(
                    "Reviewer command",
                    Input::new(&self.reviewer_command),
                    Some("Optional override. Placeholders: {prompt_file} {schema_file} {output_file} {cwd} {prompt_dir}."),
                    None,
                    cx,
                ))
                .child(field(
                    "Review timeout (seconds)",
                    div().w(px(120.0)).child(Input::new(&self.review_timeout)),
                    None,
                    self.err("review_timeout_secs"),
                    cx,
                ))
                .child(field(
                    "Keep done Tickets (days)",
                    div().w(px(120.0)).child(Input::new(&self.retention)),
                    None,
                    self.err("done_retention_days"),
                    cx,
                ))
                .child(field(
                    "Terminal text size",
                    div()
                        .flex()
                        .items_center()
                        .child(
                            Button::new("font-smaller")
                                .label("\u{2212}")
                                .disabled(self.font_size <= TERMINAL_FONT_SIZE_MIN)
                                .on_click(cx.listener(|this, _, _, cx| this.step_font_size(-1, cx))),
                        )
                        .child(value_box(format!("{} pt", self.font_size), cx).ml(space::XS))
                        .child(
                            Button::new("font-larger")
                                .label("+")
                                .ml(space::XS)
                                .disabled(self.font_size >= TERMINAL_FONT_SIZE_MAX)
                                .on_click(cx.listener(|this, _, _, cx| this.step_font_size(1, cx))),
                        ),
                    Some("Every open terminal changes when you save. Text outside terminals does not change."),
                    self.err("terminal_font_size"),
                    cx,
                ))
                .child(field(
                    "Scratch result cards",
                    Checkbox::new("scratch-result-cards")
                        .min_h(HIT_TARGET)
                        .py(space::XS)
                        .label("Raise a result card when a Scratch Session ends")
                        .checked(self.scratch_result_cards)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_scratch_result_cards(*checked, cx);
                        })),
                    Some("Ticket Sessions follow the \"Result cards\" toggle in the Ticket detail."),
                    None,
                    cx,
                ))
                .child(field(
                    "Notifications",
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            Checkbox::new("notifications")
                                .min_h(HIT_TARGET)
                                .py(space::XS)
                                .label("When Claude needs me")
                                .checked(self.notifications)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    let finished = this.notify_when_finished;
                                    this.set_notifications(*checked, finished, cx);
                                })),
                        )
                        .child(
                            Checkbox::new("notify-when-finished")
                                .min_h(HIT_TARGET)
                                .py(space::XS)
                                .label("Also when Claude finishes a turn")
                                .checked(self.notifications && self.notify_when_finished)
                                .disabled(!self.notifications)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    let on = this.notifications;
                                    this.set_notifications(on, *checked, cx);
                                })),
                        ),
                    Some("Desktop notifications for a Claude Session you are not looking at. They name its number and folder only."),
                    None,
                    cx,
                ))
                .child(field(
                    "Claude scrollback",
                    Checkbox::new("claude-scrollback")
                        .min_h(HIT_TARGET)
                        .py(space::XS)
                        .label("Keep Claude's conversation in the terminal's scrollback")
                        .checked(self.claude_scrollback)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_claude_scrollback(*checked, cx);
                        })),
                    Some("Starts Claude Code with its classic renderer, so the scrollbar works. Applies to terminals opened from now on."),
                    None,
                    cx,
                ))
                .child(field(
                    "Power",
                    Checkbox::new("keep-awake")
                        .min_h(HIT_TARGET)
                        .py(space::XS)
                        .label("Keep the computer awake while Claude works")
                        .checked(self.keep_awake)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_keep_awake(*checked, cx);
                        })),
                    Some("The screen may still turn off."),
                    None,
                    cx,
                ))
                .child(field(
                    "Idle alert (minutes)",
                    div().w(px(120.0)).child(Input::new(&self.idle_minutes)),
                    Some("A Claude Session with no message for this long is marked in the Session bar, with a notification and a sound. 0 turns it off."),
                    self.err("idle_alert_minutes"),
                    cx,
                ))
                .child(field(
                    "Sounds",
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            Checkbox::new("sounds")
                                .min_h(HIT_TARGET)
                                .py(space::XS)
                                .label("Play sounds")
                                .checked(self.sounds)
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.set_sound(None, *checked, cx);
                                })),
                        )
                        .child(self.sound_row(
                            Sound::Permission,
                            "Claude needs permission or an answer",
                            cx,
                        ))
                        .child(self.sound_row(Sound::Idle, "Idle alert", cx))
                        .child(self.sound_row(Sound::Finished, "Claude finishes a turn", cx)),
                    Some("Also while you are looking at the Session."),
                    None,
                    cx,
                ))
                .child(field(
                    "External ticket prefixes",
                    rows,
                    Some("Prefix like UX and a URL template containing {id}."),
                    None,
                    cx,
                ))
                .child(
                    div().child(
                        Button::new("add-row")
                            .label("Add prefix")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_row("", "", window, cx);
                            })),
                    ),
                )
                .child(self.repos_field(cx))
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
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(SettingsEvent::Cancelled)
                                })),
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
