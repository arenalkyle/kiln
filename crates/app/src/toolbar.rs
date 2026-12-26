//! The title bar's buttons: an icon and a label on a bordered surface, lit in the accent colour
//! while what it opens is showing. In a narrow window the label goes and the icon stays.

use gpui::{App, ClickEvent, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px};
use gpui_component::button::{Button, ButtonCustomVariant, ButtonVariants};
use gpui_component::{ActiveTheme, Icon, IconNamed, Sizable};

use crate::motion::{IconSwap, working_dot};
use crate::tokens::{HIT_TARGET, radius, space, text};
use crate::top_bar::Mark;

/// Below this window width the labels go.
pub const COMPACT_BELOW: f32 = 820.0;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One of Kiln's own icons by its path.
struct IconPath(&'static str);

impl IconNamed for IconPath {
    fn path(self) -> SharedString {
        self.0.into()
    }
}

#[derive(IntoElement)]
pub struct ToolbarButton {
    id: &'static str,
    icon: &'static str,
    label: SharedString,
    active: bool,
    compact: bool,
    count: usize,
    crossfade: bool,
    mark: Option<Mark>,
    tip: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl ToolbarButton {
    pub fn new(id: &'static str, icon: &'static str, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            icon,
            label: label.into(),
            active: false,
            compact: false,
            count: 0,
            crossfade: false,
            mark: None,
            tip: None,
            on_click: None,
        }
    }

    /// A tooltip that says more than the label, shown with or without it.
    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// What the button opens is showing.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// The icon alone, with the label as a tooltip.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// A number after the label; 0 shows none.
    pub fn count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// The icon crossfades when it changes.
    pub fn crossfade(mut self) -> Self {
        self.crossfade = true;
        self
    }

    pub fn mark(mut self, mark: Option<Mark>) -> Self {
        self.mark = mark;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for ToolbarButton {
    /// At `let variant = ButtonCustomVariant::new(cx)`: The variant's own colour is its border
    /// under the pointer.
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (surface, border, hover, pressed, ink) = if self.active {
            (
                theme.primary.opacity(0.18),
                theme.primary,
                theme.primary.opacity(0.28),
                theme.primary.opacity(0.38),
                theme.primary,
            )
        } else {
            (
                theme.secondary,
                theme.input,
                theme.secondary_hover,
                theme.secondary_active,
                theme.muted_foreground,
            )
        };
        let variant = ButtonCustomVariant::new(cx)
            .color(border)
            .foreground(theme.foreground)
            .hover(hover)
            .active(pressed);
        let mut button =
            Button::new(self.id)
                .custom(variant)
                .small()
                .h(HIT_TARGET)
                .min_w(HIT_TARGET)
                .rounded(radius::MD)
                .border_1()
                .border_color(border)
                .bg(surface)
                .tab_stop(false)
                .accessibility_label(self.tip.clone().unwrap_or_else(|| self.label.clone()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(space::XS)
                        .map(|d| {
                            let icon = if self.crossfade {
                                let icon = IconPath(self.icon);
                                IconSwap::new(self.id, icon)
                                    .color(ink)
                                    .size(px(14.0))
                                    .into_any_element()
                            } else {
                                Icon::empty()
                                    .path(self.icon)
                                    .text_color(ink)
                                    .size(px(14.0))
                                    .into_any_element()
                            };
                            let Some(mark) = self.mark else {
                                return d.child(icon);
                            };
                            let dot = working_dot(cx.theme().primary, mark == Mark::Moving);
                            d.child(
                                div().relative().flex().child(icon).child(
                                    div().absolute().top(px(-2.0)).right(px(-3.0)).child(dot),
                                ),
                            )
                        })
                        .when(!self.compact, |d| d.child(self.label.clone()))
                        .when(self.count > 0, |d| {
                            d.child(
                                div()
                                    .px(space::XS)
                                    .rounded(radius::SM)
                                    .bg(cx.theme().primary)
                                    .text_color(cx.theme().primary_foreground)
                                    .text_size(text::CAPTION)
                                    .child(self.count.to_string()),
                            )
                        }),
                );
        if let Some(tip) = self.tip.or_else(|| self.compact.then_some(self.label)) {
            button = button.tooltip(tip);
        }
        if let Some(f) = self.on_click {
            button = button.on_click(f);
        }
        button
    }
}

/// The thin rule between groups of buttons.
pub fn separator(cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(1.0))
        .h(space::LG)
        .mx(space::XS)
        .bg(cx.theme().border)
}
