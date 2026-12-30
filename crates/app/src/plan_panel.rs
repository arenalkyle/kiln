//! The Plan panel (`docs/UI.md`, "Plan panel"): the plan of the main window's focused Session.

use std::path::PathBuf;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, Render, SharedString, Subscription, Window, actions, div, prelude::*,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::{ActiveTheme, Icon, Sizable};
use kiln_core::settings::Side;
use kiln_core::ticket::tick_criterion;
use kiln_core::windows::MAIN_WINDOW;

use crate::motion::{busy_after, wipe_in_from_side};
use crate::plan_model::{Section, sections};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::paint_probe;
use crate::writes::{QUIT_LIMIT, Writes};

actions!(plan_panel, [PlanClose]);

/// Esc closes the panel while the keyboard is in it.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", PlanClose, Some("PlanPanel"))]);
}

/// The panel asks to be closed.
pub struct ClosePlan;

pub struct PlanPanel {
    area: Entity<TerminalArea>,
    on_right: bool,
    focus: FocusHandle,
    writes: Writes,
    /// Why the last tick was not written.
    /// Shown while the plan listed has that Ticket file.
    error: Option<(PathBuf, String)>,
    _subs: [Subscription; 2],
}

impl EventEmitter<ClosePlan> for PlanPanel {}

impl Focusable for PlanPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PlanPanel {
    pub fn new(area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        let subs = [
            cx.observe(&area, |_, _, cx| cx.notify()),
            cx.on_app_quit(|this: &mut Self, _| {
                this.writes.drain(QUIT_LIMIT);
                async {}
            }),
        ];
        Self {
            area,
            on_right: true,
            focus: cx.focus_handle(),
            writes: Writes::default(),
            error: None,
            _subs: subs,
        }
    }

    pub fn set_side(&mut self, side: Side, cx: &mut Context<Self>) {
        self.on_right = side == Side::Right;
        cx.notify();
    }

    /// What it lists; `None` when the focused Session has no plan.
    pub fn listed(&self, cx: &App) -> Option<Vec<Section>> {
        let area = self.area.read(cx);
        let terminal = area.active_terminal(MAIN_WINDOW)?;
        area.plan(terminal).map(sections)
    }

    /// Waits for the writes still queued, before the app quits.
    pub(crate) fn drain_writes(&self) {
        self.writes.drain(QUIT_LIMIT);
    }

    /// Ticks or unticks criterion `n` (from 1) in the Ticket at `path`, if it still reads `text`.
    pub fn tick(
        &mut self,
        path: PathBuf,
        n: usize,
        text: String,
        ticked: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.area.read(cx).workspace().cloned() else {
            return;
        };
        let target = path.to_string_lossy();
        let Some(turn) = self.writes.begin(&target, &format!("tick {n} {ticked}")) else {
            return;
        };
        self.error = None;
        let id = turn.id;
        let written = path.clone();
        let job =
            cx.background_spawn(turn.run(move || tick_criterion(&ws, &path, n, &text, ticked)));
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.writes.finish(id);
                match result {
                    Ok(_) => this
                        .area
                        .update(cx, |a, cx| a.set_plan_tick(&written, n, ticked, cx)),
                    Err(e) => this.error = Some((written, e.to_string())),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn section(at: usize, section: Section, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let path = section.path;
        let criteria: Vec<_> = section
            .criteria
            .into_iter()
            .enumerate()
            .map(|(n, c)| {
                let (path, text) = (path.clone(), c.text.clone());
                let checkbox =
                    Checkbox::new(SharedString::from(format!("plan-criterion-{at}-{n}")))
                        .checked(c.ticked)
                        .label(c.text)
                        .min_h(HIT_TARGET)
                        .items_center()
                        .on_click(cx.listener(move |this, ticked: &bool, _, cx| {
                            this.tick(path.clone(), n + 1, text.clone(), *ticked, cx);
                        }));
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .child(checkbox)
                    .child(paint_probe("plan-criterion"))
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(space::XS)
            .px(space::MD)
            .py(space::XS)
            .child(
                div()
                    .text_size(text::BODY)
                    .when(section.current, |d| d.font_weight(FontWeight::BOLD))
                    .child(section.heading),
            )
            .children(criteria)
            .when(section.unreadable, |d| {
                d.child(
                    div()
                        .text_size(text::SMALL)
                        .text_color(cx.theme().muted_foreground)
                        .child("Criteria could not be read"),
                )
            })
    }
}

impl Render for PlanPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = self.listed(cx);
        let theme = cx.theme();
        let (sidebar, foreground, muted, danger) = (
            theme.sidebar,
            theme.foreground,
            theme.muted_foreground,
            theme.danger,
        );
        let note = |colour, text: SharedString| {
            div()
                .flex_none()
                .px(space::MD)
                .py(space::XS)
                .text_size(text::SMALL)
                .text_color(colour)
                .child(text)
        };
        let saving = self.writes.busy().then(|| {
            busy_after(note(muted, "Saving\u{2026}".into()), "plan-saving").into_any_element()
        });
        let error = self
            .error
            .as_ref()
            .filter(|(path, _)| listed.iter().flatten().any(|s| s.path == *path))
            .map(|(_, e)| note(danger, e.clone().into()));
        let close = Button::new("plan-close")
            .ghost()
            .xsmall()
            .h(HIT_TARGET)
            .w(HIT_TARGET)
            .icon(Icon::empty().path("icons/window-close.svg"))
            .tooltip("Close")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ClosePlan)));
        let title = div()
            .flex()
            .flex_none()
            .items_center()
            .px(space::MD)
            .pt(space::SM)
            .child(
                div()
                    .text_size(text::BODY)
                    .font_weight(FontWeight::BOLD)
                    .child("Plan"),
            )
            .child(div().ml_auto().child(close));
        let list = div().id("plan-list").flex_1().min_h_0().overflow_y_scroll();
        let list = match listed {
            Some(listed) => list.children(
                listed
                    .into_iter()
                    .enumerate()
                    .map(|(at, s)| Self::section(at, s, cx)),
            ),
            None => list.child(
                div()
                    .px(space::MD)
                    .py(space::XS)
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child("No plan"),
            ),
        };
        let body = div()
            .size_full()
            .flex()
            .flex_col()
            .child(title)
            .child(list)
            .children(saving)
            .children(error);
        div()
            .id("plan-panel")
            .key_context("PlanPanel")
            .track_focus(&self.focus)
            .size_full()
            .bg(sidebar)
            .text_color(foreground)
            .on_action(cx.listener(|_, _: &PlanClose, _, cx| cx.emit(ClosePlan)))
            .child(wipe_in_from_side("plan-reveal", self.on_right, body))
            .child(paint_probe("plan"))
    }
}
