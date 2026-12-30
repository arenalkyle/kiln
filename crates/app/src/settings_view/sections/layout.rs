//! The side of the window each panel is on.

use gpui::{Context, Div, SharedString, Window, div, prelude::*, px};
use gpui_component::button::Button;
use gpui_component::checkbox::Checkbox;
use gpui_component::{Disableable, Selectable};
use kiln_core::Settings;
use kiln_core::settings::{PanelSides, Side};

use crate::panel_sides::Panel;
use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Part, Section, Setting};
use crate::tokens::{HIT_TARGET, space, text};
use crate::top_bar::{TOP_ITEMS, TopItem, label_of, moved, name_of, ordered, saved_order};

/// Every panel with its name, in the order of the rows.
const PANELS: [(Panel, &str); 5] = [
    (Panel::Sessions, "Session bar"),
    (Panel::Tickets, "Tickets"),
    (Panel::Diff, "Diff"),
    (Panel::Todo, "Todo"),
    (Panel::Ghosts, "Ghosts"),
];

fn side_mut(sides: &mut PanelSides, panel: Panel) -> &mut Side {
    match panel {
        Panel::Sessions => &mut sides.sessions,
        Panel::Tickets => &mut sides.tickets,
        Panel::Diff => &mut sides.diff,
        Panel::Todo => &mut sides.todo,
        Panel::Ghosts => &mut sides.ghosts,
        Panel::Settings => unreachable!("Settings has no side choice"),
    }
}

pub(in crate::settings_view) struct State {
    top_order: Vec<TopItem>,
    pub(in crate::settings_view) top_hidden: Vec<String>,
    top_reset: bool,
    panel_sides: PanelSides,
}

impl State {
    pub(in crate::settings_view) fn new(
        s: &Settings,
        _: &mut Window,
        _: &mut Context<SettingsView>,
    ) -> Self {
        Self {
            top_order: ordered(&s.top_bar.order),
            top_hidden: in_top_order(s.top_bar.hidden.clone()),
            top_reset: false,
            panel_sides: s.panel_sides.clone(),
        }
    }
}

impl SettingsView {
    /// Puts `panel` on `side` in the page; it applies on Save.
    pub fn set_panel_side(&mut self, panel: Panel, side: Side, cx: &mut Context<Self>) {
        *side_mut(&mut self.layout.panel_sides, panel) = side;
        cx.notify();
    }

    pub fn set_top_item(&mut self, item: TopItem, shown: bool, cx: &mut Context<Self>) {
        let name = name_of(item);
        self.layout.top_hidden.retain(|h| h != name);
        if !shown && item != TopItem::Settings {
            self.layout.top_hidden.push(name.to_string());
        }
        self.layout.top_hidden = in_top_order(std::mem::take(&mut self.layout.top_hidden));
        cx.notify();
    }

    pub(in crate::settings_view) fn take_top_order(&mut self, current: &[String]) {
        let edited =
            self.layout.top_reset || self.layout.top_order != ordered(&self.baseline.top_bar.order);
        if !edited {
            self.layout.top_order = ordered(current);
        }
        self.settings.top_bar.order = current.to_vec();
        self.baseline.top_bar.order = current.to_vec();
    }

    pub fn move_top_item(&mut self, item: TopItem, by: isize, cx: &mut Context<Self>) {
        if let Some(at) = self.layout.top_order.iter().position(|i| *i == item) {
            self.layout.top_order =
                moved(&self.layout.top_order, item, at.saturating_add_signed(by));
            cx.notify();
        }
    }
}

pub(in crate::settings_view) const SECTION: Section = Section {
    title: "Layout",
    rows: &[
        Setting {
            key: "panel_sides",
            name: "Panel sides",
            description: "The side of the window each panel is on. The Session bar moves in \
                          detached windows too.",
            default: "Session bar and Tickets left; Diff, Todo and Ghosts right",
            changes: Part::Sidebar,
            control: Some(Control {
                labelled: false,
                draw: draw_sides,
                store: |view, s, _, _| s.panel_sides = view.layout.panel_sides.clone(),
                reset: Some(|view, s, _, cx| {
                    view.layout.panel_sides = s.panel_sides.clone();
                    cx.notify();
                }),
            }),
        },
        Setting::hidden(
            "pinned_folders",
            "Pinned folders",
            "Folders kept at the top of the start box.",
            "None",
            Part::Text,
        ),
        Setting {
            key: "top_bar",
            name: "Top bar",
            description: "The order of the top bar's buttons and which are hidden.",
            default: "All shown",
            changes: Part::Text,
            control: Some(Control {
                labelled: false,
                draw: draw_top_bar,
                store: |view, s, _, _| {
                    if view.layout.top_reset {
                        s.top_bar.order.clear();
                    }
                    if ordered(&s.top_bar.order) != view.layout.top_order {
                        let names = saved_order(&s.top_bar.order, &view.layout.top_order);
                        s.top_bar.order = if view.layout.top_order == ordered(&[])
                            && names.len() == TOP_ITEMS.len()
                        {
                            Vec::new()
                        } else {
                            names
                        };
                    }
                    s.top_bar.hidden = view.layout.top_hidden.clone();
                },
                reset: Some(|view, s, _, cx| {
                    view.layout.top_reset = true;
                    view.layout.top_order = ordered(&s.top_bar.order);
                    view.layout.top_hidden = in_top_order(s.top_bar.hidden.clone());
                    cx.notify();
                }),
            }),
        },
    ],
};

pub(in crate::settings_view) fn in_top_order(mut hidden: Vec<String>) -> Vec<String> {
    hidden.sort_by_key(|h| {
        TOP_ITEMS
            .iter()
            .position(|(_, name, _)| name == h)
            .unwrap_or(TOP_ITEMS.len())
    });
    hidden.dedup();
    hidden
}

fn draw_top_bar(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let last = view.layout.top_order.len().saturating_sub(1);
    view.layout.top_order.iter().enumerate().fold(
        div().flex().flex_col().gap(space::XS),
        |list, (at, &item)| {
            let (name, label) = (name_of(item), label_of(item));
            let fixed = item == TopItem::Settings;
            let shown = fixed || !view.layout.top_hidden.iter().any(|h| h == name);
            let step = |side: &str, text: &'static str, by: isize, off: bool| {
                Button::new(SharedString::from(format!("top-{side}-{name}")))
                    .label(text)
                    .accessibility_label(format!("Move {label} {side}"))
                    .disabled(off)
                    .on_click(cx.listener(move |this, _, _, cx| this.move_top_item(item, by, cx)))
            };
            let left = step("left", "Move left", -1, at == 0);
            let right = step("right", "Move right", 1, at == last);
            list.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(space::SM)
                    .child(
                        div().w(px(96.0)).child(
                            Checkbox::new(SharedString::from(format!("top-item-{name}")))
                                .min_h(HIT_TARGET)
                                .py(space::XS)
                                .label(label)
                                .checked(shown)
                                .disabled(fixed)
                                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                    this.set_top_item(item, *on, cx);
                                })),
                        ),
                    )
                    .child(left)
                    .child(right),
            )
        },
    )
}

fn draw_sides(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let mut sides = view.layout.panel_sides.clone();
    PANELS.into_iter().fold(
        div().flex().flex_col().gap(space::XS),
        |rows, (panel, name)| {
            let now = *side_mut(&mut sides, panel);
            let row = [(Side::Left, "Left"), (Side::Right, "Right")]
                .into_iter()
                .fold(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(space::SM)
                        .child(div().w(px(96.0)).text_size(text::SMALL).child(name)),
                    |row, (side, label)| {
                        row.child(
                            Button::new(SharedString::from(format!(
                                "side-{}-{label}",
                                panel.name()
                            )))
                            .label(label)
                            .accessibility_label(format!("{name}: {label}"))
                            .selected(now == side)
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.set_panel_side(panel, side, cx),
                            )),
                        )
                    },
                );
            rows.child(row)
        },
    )
}
