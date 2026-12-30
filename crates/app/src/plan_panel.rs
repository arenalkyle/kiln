//! The Plan panel (`docs/UI.md`, "Plan panel"): the plan of the main window's focused Session.

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement,
    KeyBinding, Render, SharedString, Subscription, Window, actions, div, prelude::*,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::{ActiveTheme, Disableable, Icon, Sizable};
use kiln_core::settings::Side;
use kiln_core::windows::MAIN_WINDOW;

use crate::motion::wipe_in_from_side;
use crate::plan_model::{Section, sections};
use crate::terminal_area::TerminalArea;
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::paint_probe;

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
    _sub: Subscription,
}

impl EventEmitter<ClosePlan> for PlanPanel {}

impl Focusable for PlanPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PlanPanel {
    pub fn new(area: Entity<TerminalArea>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&area, |_, _, cx| cx.notify());
        Self {
            area,
            on_right: true,
            focus: cx.focus_handle(),
            _sub: sub,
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

    fn section(at: usize, section: Section) -> impl IntoElement {
        let criteria = section.criteria.into_iter().enumerate().map(move |(n, c)| {
            Checkbox::new(SharedString::from(format!("plan-criterion-{at}-{n}")))
                .checked(c.ticked)
                .disabled(true)
                .label(c.text)
        });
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
    }
}

impl Render for PlanPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let listed = self.listed(cx);
        let theme = cx.theme();
        let (sidebar, foreground, muted) =
            (theme.sidebar, theme.foreground, theme.muted_foreground);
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
                    .map(|(at, s)| Self::section(at, s)),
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
        let body = div().size_full().flex().flex_col().child(title).child(list);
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
