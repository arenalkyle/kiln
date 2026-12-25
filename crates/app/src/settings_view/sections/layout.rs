//! The side of the window each panel is on.

use gpui::{Context, Div, SharedString, div, prelude::*, px};
use gpui_component::Selectable;
use gpui_component::button::Button;
use kiln_core::settings::{PanelSides, Side};

use crate::panel_sides::Panel;
use crate::settings_view::SettingsView;
use crate::settings_view::registry::{Control, Part, Section, Setting};
use crate::tokens::{space, text};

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
    }
}

impl SettingsView {
    /// Puts `panel` on `side` in the page; it applies on Save.
    pub fn set_panel_side(&mut self, panel: Panel, side: Side, cx: &mut Context<Self>) {
        *side_mut(&mut self.panel_sides, panel) = side;
        cx.notify();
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
                store: |view, s, _, _| s.panel_sides = view.panel_sides.clone(),
                reset: Some(|view, s, _, cx| {
                    view.panel_sides = s.panel_sides.clone();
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
        Setting::hidden(
            "top_bar",
            "Top bar",
            "The order of the top bar's buttons and which are hidden.",
            "All shown",
            Part::Text,
        ),
    ],
};

fn draw_sides(view: &SettingsView, _: &Setting, cx: &mut Context<SettingsView>) -> Div {
    let mut sides = view.panel_sides.clone();
    PANELS.into_iter().fold(
        div().flex().flex_col().gap(space::XS),
        |rows, (panel, name)| {
            let now = *side_mut(&mut sides, panel);
            let row = [(Side::Left, "Left"), (Side::Right, "Right")]
                .into_iter()
                .fold(
                    div()
                        .flex()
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
