//! What a setting changes, drawn: a small Kiln window with that part highlighted, following the
//! unsaved value. Which setting it shows is decided here too.

use std::collections::HashMap;

use gpui::{App, Context, Div, FocusHandle, FontWeight, SharedString, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;
use gpui_component::button::Button;
use kiln_core::{ReviewerCli, Settings};

use super::SettingsView;
use super::registry::{self, Errors, Part, Setting};
use crate::motion::wipe_in;
use crate::panel_sides::{Columns, Panel, Share, arrange};
use crate::sound::{self, Sound};
use crate::tokens::{HIT_TARGET, QUIET_OPACITY, radius, space, text};

/// The width of the preview beside the rows.
pub(super) const PANEL_WIDTH: f32 = 300.0;
/// From this window width the preview is beside the rows; under it, under the focused row.
pub(super) const PANEL_FROM: f32 = 1100.0;
/// The height of the drawn window.
const WINDOW_HEIGHT: f32 = 170.0;

/// Which setting the preview shows.
pub(super) struct Previews {
    /// The row last under the pointer, until the pointer leaves the rows and the preview.
    pub hovered: Option<&'static str>,
    /// The row with the keyboard focus.
    pub focused: Option<&'static str>,
    changed: Option<&'static str>,
    /// What each row showed at the last look, to tell which one changed.
    seen: HashMap<&'static str, (Settings, Errors)>,
    /// A handle for each row, never a tab stop.
    pub rows: HashMap<&'static str, FocusHandle>,
    /// Keeps the preview while its own button has the keyboard.
    pub panel: FocusHandle,
}

impl Previews {
    pub fn new(cx: &mut App) -> Self {
        Self {
            hovered: None,
            focused: None,
            changed: None,
            seen: HashMap::new(),
            rows: registry::shown()
                .map(|(row, _)| (row.key, cx.focus_handle()))
                .collect(),
            panel: cx.focus_handle(),
        }
    }

    /// The setting to show: under the pointer or with the focus, else the last one changed.
    pub fn shown(&self) -> Option<&'static str> {
        self.hovered.or(self.focused).or(self.changed)
    }
}

/// The drawn window for one setting.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Picture {
    /// The highlighted part.
    pub scene: Part,
    /// Every panel on its side, drawn instead of the usual window.
    pub sides: Option<Columns>,
    /// The Ticket sidebar, with the days a done Ticket stays.
    pub sidebar: Option<u32>,
    pub command: String,
    pub font_size: u32,
    pub scrollbar: bool,
    /// The minutes of the idle mark in the Session bar.
    pub idle: Option<u32>,
    pub card: Option<&'static str>,
    pub notification: Option<&'static str>,
}

/// `None` for a setting with nothing to see.
pub(super) fn picture(row: &Setting, s: &Settings) -> Option<Picture> {
    if matches!(row.changes, Part::Text | Part::Sound) {
        return None;
    }
    let card = match row.key {
        "reviewer_cli" => match s.reviewer_cli {
            ReviewerCli::Codex => Some("Review: codex"),
            ReviewerCli::Copilot => Some("Review: copilot"),
            ReviewerCli::None => None,
        },
        _ => s.result_cards.then_some("Result card"),
    };
    let notification = match row.key {
        "notify_when_finished" => {
            (s.notifications && s.notify_when_finished).then_some("Claude finished")
        }
        _ => s.notifications.then_some("Claude needs you"),
    };
    let sides = (row.key == "panel_sides").then(|| {
        let share = Share {
            width: 0.0,
            had: 0.0,
        };
        let open = [Panel::Tickets, Panel::Diff, Panel::Todo, Panel::Ghosts].map(|p| (p, share));
        arrange(&s.panel_sides, Some(0.0), &open, f32::MAX)
    });
    Some(Picture {
        scene: row.changes,
        sides,
        sidebar: s.tickets_enabled.then_some(s.done_retention_days),
        command: s.agent_command.clone(),
        font_size: s.terminal_font_size,
        scrollbar: s.claude_scrollback,
        idle: (s.idle_alert_minutes > 0).then_some(s.idle_alert_minutes),
        card: card.filter(|_| row.changes == Part::Card),
        notification: notification.filter(|_| row.changes == Part::Notification),
    })
}

/// When a saved change applies, for the settings where that is not at once.
fn takes_effect(key: &str) -> Option<&'static str> {
    match key {
        "agent_command" | "no_comment_repos" => Some("Sessions started after you save."),
        "claude_scrollback" => Some("Terminals opened after you save."),
        _ => None,
    }
}

fn sound_of(key: &str) -> Option<Sound> {
    match key {
        "sounds" | "sound_permission" => Some(Sound::Permission),
        "sound_idle" => Some(Sound::Idle),
        "sound_finished" => Some(Sound::Finished),
        _ => None,
    }
}

/// One part of the drawn window: outlined if the setting changes it, quiet if not.
fn part(of: Part, picture: &Picture, cx: &App) -> Div {
    let base = div().border_1().rounded(radius::SM);
    if of == picture.scene {
        base.border_color(cx.theme().primary)
    } else {
        base.border_color(cx.theme().border).opacity(QUIET_OPACITY)
    }
}

fn line(width: f32, cx: &App) -> Div {
    div()
        .w(px(width))
        .h(px(4.0))
        .flex_none()
        .rounded(radius::SM)
        .bg(cx.theme().muted_foreground)
}

/// The window with every panel open, each on its side of the terminals.
fn panels(columns: &Columns, cx: &App) -> Div {
    let column = |panel: Panel, side: &str| {
        let name = match panel {
            Panel::Sessions => "Sessions",
            Panel::Tickets => "Tickets",
            Panel::Diff => "Diff",
            Panel::Todo => "Todo",
            Panel::Ghosts => "Ghosts",
            Panel::Settings => "Settings",
        };
        let body = div()
            .h_full()
            .w(px(36.0))
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().primary)
            .rounded(radius::SM)
            .text_size(px(8.0))
            .child(name);
        div().flex_none().h_full().child(wipe_in(
            SharedString::from(format!("preview-side-{name}-{side}")),
            body,
        ))
    };
    div()
        .w_full()
        .h(px(WINDOW_HEIGHT))
        .flex()
        .gap(px(2.0))
        .p(space::XS)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(radius::MD)
        .children(columns.left.iter().map(|c| column(c.panel, "left")))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .border_1()
                .rounded(radius::SM)
                .border_color(cx.theme().border)
                .opacity(QUIET_OPACITY),
        )
        .children(columns.right.iter().rev().map(|c| column(c.panel, "right")))
}

fn drawing(p: &Picture, cx: &App) -> Div {
    if let Some(columns) = &p.sides {
        return panels(columns, cx);
    }
    let label = |s: String| div().text_size(px(9.0)).child(s);
    let session = part(Part::SessionBar, p, cx)
        .flex()
        .flex_none()
        .items_center()
        .gap(space::XS)
        .px(space::XS)
        .h(px(20.0))
        .child(line(36.0, cx))
        .child(line(36.0, cx))
        .children(
            p.idle
                .map(|m| wipe_in("preview-idle", label(format!("idle {m} min")))),
        );
    let sidebar = p.sidebar.map(|days| {
        let bar = part(Part::Sidebar, p, cx)
            .flex()
            .flex_col()
            .h_full()
            .w(px(64.0))
            .p(space::XS)
            .gap(space::XS)
            .child(line(44.0, cx))
            .child(line(36.0, cx))
            .child(line(48.0, cx))
            .child(label(format!("Done {days} d")));
        div()
            .flex_none()
            .h_full()
            .child(wipe_in("preview-sidebar", bar))
    });
    let terminal = part(Part::Terminal, p, cx)
        .flex()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(space::XS)
                .p(space::XS)
                .child(
                    div()
                        .text_size(px(p.font_size as f32 * 0.7))
                        .truncate()
                        .child(format!("$ {}", p.command)),
                )
                .child(line(90.0, cx))
                .child(line(60.0, cx)),
        )
        .children(p.scrollbar.then(|| {
            wipe_in(
                "preview-scrollbar",
                div()
                    .w(px(4.0))
                    .h(px(48.0))
                    .rounded(radius::SM)
                    .bg(cx.theme().muted_foreground),
            )
        }));
    let popup = |id: &'static str, of: Part, words: &'static str| {
        let body = part(of, p, cx)
            .p(space::XS)
            .bg(cx.theme().background)
            .child(label(words.to_string()));
        div().absolute().right(space::SM).child(wipe_in(id, body))
    };
    div()
        .relative()
        .w_full()
        .h(px(WINDOW_HEIGHT))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(space::XS)
        .border_1()
        .border_color(cx.theme().border)
        .rounded(radius::MD)
        .child(session)
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(px(2.0))
                .children(sidebar)
                .child(terminal),
        )
        .child(
            part(Part::StatusBar, p, cx)
                .flex()
                .flex_none()
                .items_center()
                .gap(space::SM)
                .px(space::XS)
                .h(px(16.0))
                .child(line(28.0, cx))
                .child(line(40.0, cx)),
        )
        .children(
            p.card
                .map(|words| popup("preview-card", Part::Card, words).top(px(36.0))),
        )
        .children(
            p.notification.map(|words| {
                popup("preview-notification", Part::Notification, words).bottom(px(28.0))
            }),
        )
}

impl SettingsView {
    /// The settings as the page shows them now, saved or not.
    pub(super) fn draft(&self, cx: &App) -> Settings {
        let mut s = self.baseline.clone();
        let mut errors = Errors::new();
        for (_, control) in registry::shown() {
            (control.store)(self, &mut s, &mut errors, cx);
        }
        s
    }

    /// Notes which row has the focus and which one changed since the last look.
    pub(super) fn watch_rows(&mut self, window: &Window, cx: &App) {
        for (row, control) in registry::shown() {
            let mut s = self.baseline.clone();
            let mut errors = Errors::new();
            (control.store)(self, &mut s, &mut errors, cx);
            let now = (s, errors);
            if self.preview.seen.get(row.key) != Some(&now)
                && self.preview.seen.insert(row.key, now).is_some()
            {
                self.preview.changed = Some(row.key);
            }
        }
        if self.preview.panel.contains_focused(window, cx) {
            return;
        }
        let focused = self
            .preview
            .rows
            .iter()
            .find(|(_, handle)| handle.contains_focused(window, cx))
            .map(|(key, _)| *key);
        if focused != self.preview.focused {
            self.preview.focused = focused;
            if focused.is_some() {
                self.preview.hovered = None;
            }
        }
    }

    /// Leaves the keyboard on the row when the control that has it is about to go.
    pub(super) fn keep_row_focus(&self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.preview.rows.get(key)
            && handle.contains_focused(window, cx)
        {
            window.focus(handle, cx);
        }
    }

    /// The drawn window, then what the setting does, its default and when it applies.
    pub(super) fn preview_of(
        &self,
        row: &'static Setting,
        draft: &Settings,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = cx.theme().muted_foreground;
        let drawn = picture(row, draft).map(|p| {
            div().child(wipe_in(
                SharedString::from(format!("preview-{}", row.key)),
                drawing(&p, cx),
            ))
        });
        let play = sound_of(row.key).map(|sound| {
            div().flex().child(
                Button::new("preview-play")
                    .h(HIT_TARGET)
                    .label("Play")
                    .accessibility_label(format!("Play: {}", row.name))
                    .on_click(move |_, _, cx| sound::play(sound, cx)),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(space::SM)
            .children(drawn)
            .child(
                div()
                    .text_size(text::BODY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(row.name),
            )
            .child(div().text_size(text::SMALL).child(row.description))
            .child(
                div()
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child(format!("Default: {}", row.default)),
            )
            .children(takes_effect(row.key).map(|when| {
                div()
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child(format!("Takes effect: {when}"))
            }))
            .children(play)
    }

    /// The preview beside the rows.
    pub(super) fn preview_panel(
        &self,
        draft: &Settings,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let row = self.preview.shown().and_then(|key| {
            registry::shown()
                .find(|(row, _)| row.key == key)
                .map(|(row, _)| row)
        });
        let body = match row {
            Some(row) => self.preview_of(row, draft, cx),
            None => div()
                .text_size(text::SMALL)
                .text_color(cx.theme().muted_foreground)
                .child("Point at a setting to see what it changes."),
        };
        div()
            .id("settings-preview")
            .track_focus(&self.preview.panel)
            .flex_none()
            .w(px(PANEL_WIDTH))
            .h_full()
            .overflow_y_scroll()
            .p(space::LG)
            .border_l_1()
            .border_color(cx.theme().border)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_view::registry::SECTIONS;

    fn row(key: &str) -> &'static Setting {
        SECTIONS
            .iter()
            .flat_map(|s| s.rows)
            .find(|r| r.key == key)
            .expect("a row")
    }

    #[test]
    fn every_row_has_a_scene_or_is_text_only() {
        for row in SECTIONS.iter().flat_map(|s| s.rows) {
            let text_only = matches!(row.changes, Part::Text | Part::Sound);
            let drawn = picture(row, &Settings::default());
            assert_eq!(drawn.is_none(), text_only, "{}", row.key);
        }
    }

    #[test]
    fn the_picture_follows_the_value() {
        let mut s = Settings::default();
        let tickets = row("tickets_enabled");
        assert_eq!(picture(tickets, &s).expect("drawn").sidebar, None);
        s.tickets_enabled = true;
        assert!(picture(tickets, &s).expect("drawn").sidebar.is_some());

        let reviewer = row("reviewer_cli");
        assert_eq!(picture(reviewer, &s).expect("drawn").card, None);
        s.reviewer_cli = ReviewerCli::Codex;
        assert_eq!(
            picture(reviewer, &s).expect("drawn").card,
            Some("Review: codex")
        );

        let finished = row("notify_when_finished");
        s.notifications = false;
        assert_eq!(picture(finished, &s).expect("drawn").notification, None);

        let layout = row("panel_sides");
        s.panel_sides.sessions = kiln_core::settings::Side::Right;
        let drawn = picture(layout, &s).expect("drawn").sides.expect("panels");
        assert_eq!(drawn.all().count(), 5);
        assert_eq!(drawn.right.first().map(|c| c.panel), Some(Panel::Sessions));
    }
}
