use gpui::{
    AnyElement, App, Context, Div, Entity, FontWeight, ScrollHandle, SharedString, Stateful,
    Window, div, prelude::*, px,
};
use gpui_base::ScrollBounce;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputState};
use gpui_component::scroll::ScrollableElement;
use gpui_component::{ActiveTheme, Selectable};

use super::registry::{Control, SECTIONS, Section, Setting};
use super::save::quit_row;
use super::{ChosenSection, LIST_WIDTH, ROW_WIDTH, SettingsView};
use crate::tokens::{HIT_TARGET, space, text};
use crate::ui::error_text;

impl SettingsView {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut App) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Leaves the keyboard on the row when the control that has it is about to go.
    pub(super) fn keep_row_focus(&self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.rows.get(key)
            && handle.contains_focused(window, cx)
        {
            window.focus(handle, cx);
        }
    }

    /// Takes the keyboard: to the question if one is asked, else to the search box.
    pub(crate) fn take_keyboard(&self, window: &mut Window, cx: &mut App) {
        if self.saving.asking {
            window.focus(&self.saving.keep_editing, cx);
        } else {
            self.focus_search(window, cx);
        }
    }

    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub(super) fn choose(&mut self, section: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.set_global(ChosenSection(section));
        self.scroll = ScrollHandle::new();
        self.nav.query = SharedString::default();
        self.clear_search(window, cx);
    }

    /// The sections on screen, each with its rows: the chosen one, or what the search finds.
    pub(super) fn listed(
        &self,
        cx: &App,
    ) -> Vec<(&'static Section, Vec<(&'static Setting, &'static Control)>)> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let chosen = cx
            .try_global::<ChosenSection>()
            .copied()
            .unwrap_or_default();
        SECTIONS
            .iter()
            .enumerate()
            .filter(|(i, _)| !query.is_empty() || *i == chosen.0)
            .map(|(_, section)| {
                let rows = section
                    .shown()
                    .filter(|(row, _)| row.matches(&query))
                    .collect::<Vec<_>>();
                (*section, rows)
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect()
    }

    /// Opens the section of the row and scrolls to it.
    pub(super) fn show_row(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(section) = SECTIONS
            .iter()
            .position(|s| s.shown().any(|(row, _)| row.key == key))
        else {
            return;
        };
        self.choose(section, window, cx);
        if let Some(i) = SECTIONS[section]
            .shown()
            .position(|(row, _)| row.key == key)
        {
            self.scroll.scroll_to_item(i + 1);
        }
    }

    /// Opens the section of the row, as a click in the list of sections does.
    pub fn open_section_of(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_row(key, window, cx);
        cx.notify();
    }

    pub(super) fn setting_row(
        &self,
        row: &'static Setting,
        control: &'static Control,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = cx.theme().muted_foreground;
        let mut col = div()
            .id(SharedString::from(format!("row-{}", row.key)))
            .track_focus(&self.rows[row.key])
            .w_full()
            .max_w(px(ROW_WIDTH))
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::XS);
        if !control.labelled {
            col = col.child(div().text_size(text::BODY).child(row.name));
        }
        col = col
            .child((control.draw)(self, row, cx))
            .child(
                div()
                    .text_size(text::SMALL)
                    .text_color(muted)
                    .child(row.description),
            )
            .children(self.err(row.key).map(|e| error_text(e, cx)));
        if control.reset.is_some() && self.differs_from_default(control, cx) {
            col = col.child(
                div().flex().child(
                    Button::new(SharedString::from(format!("reset-{}", row.key)))
                        .ghost()
                        .h(HIT_TARGET)
                        .label("Reset to default")
                        .accessibility_label(format!("Reset {} to default", row.name))
                        .tooltip(format!("Default: {}", row.default))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.reset(row.key, window, cx);
                        })),
                ),
            );
        }
        col
    }

    /// The rows on screen under a heading for each section, as direct children of the scrolled
    /// area so that it can scroll to one of them.
    pub(super) fn content(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let searching = !self.search.read(cx).value().trim().is_empty();
        for (section, rows) in self.listed(cx) {
            out.push(
                div()
                    .w_full()
                    .max_w(px(ROW_WIDTH))
                    .flex_none()
                    .text_size(text::TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(section.title)
                    .into_any_element(),
            );
            for (row, control) in rows {
                out.push(self.setting_row(row, control, cx).into_any_element());
            }
            if !searching && std::ptr::eq(section, SECTIONS[0]) && !cfg!(target_os = "macos") {
                out.push(quit_row().into_any_element());
            }
        }
        if out.is_empty() {
            out.push(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child("No setting matches.")
                    .into_any_element(),
            );
        }
        out
    }

    pub(super) fn section_list(&self, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let chosen = cx
            .try_global::<ChosenSection>()
            .copied()
            .unwrap_or_default();
        let searching = !self.search.read(cx).value().trim().is_empty();
        let list = div()
            .id("settings-sections")
            .flex()
            .flex_none()
            .gap(space::XS);
        let list = if narrow {
            list.flex_row().flex_wrap().px(space::XL).pb(space::SM)
        } else {
            list.flex_col()
                .w(px(LIST_WIDTH))
                .min_h_0()
                .p(space::MD)
                .overflow_y_scroll()
        };
        SECTIONS
            .iter()
            .enumerate()
            .filter(|(_, s)| s.shown().next().is_some())
            .fold(list, |list, (i, section)| {
                list.child(
                    Button::new(SharedString::from(format!("section-{i}")))
                        .ghost()
                        .h(HIT_TARGET)
                        .label(section.title)
                        .selected(!searching && i == chosen.0)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(i, window, cx)),
                        ),
                )
            })
    }

    pub(super) fn watch_search(search: &Entity<InputState>, cx: &mut Context<Self>) {
        cx.observe(search, |this, search, cx| {
            let query = search.read(cx).value();
            if query != this.nav.query {
                this.nav.query = query;
                this.scroll.set_offset(Default::default());
            }
            cx.notify();
        })
        .detach();
    }

    pub(super) fn open_revealed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.reveal.take() {
            self.show_row(key, window, cx);
        }
    }

    pub(super) fn header(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(space::SM)
            .px(space::XL)
            .py(space::MD)
            .child(
                div()
                    .text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(
                div()
                    .max_w(px(ROW_WIDTH))
                    .child(Input::new(&self.search).cleanable(true)),
            )
            .children(self.refused_notice().map(|text| error_text(&text, cx)))
    }

    pub(super) fn body(&self, narrow: bool, cx: &mut Context<Self>) -> Div {
        let content = self.content(cx);
        let area = div()
            .id("settings-scroll")
            .size_full()
            .flex()
            .flex_col()
            .gap(space::LG)
            .px(space::XL)
            .py(space::MD)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(content);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .map(|body| {
                if narrow {
                    body.flex_col()
                } else {
                    body.flex_row()
                }
            })
            .child(self.section_list(narrow, cx))
            .child(
                div()
                    .id("settings-rows")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .child(
                                ScrollBounce::new("settings-bounce", &self.scroll, area)
                                    .enabled(true),
                            )
                            .vertical_scrollbar(&self.scroll),
                    ),
            )
    }
}

#[derive(Default)]
pub(in crate::settings_view) struct State {
    /// The search text at the last change, to scroll back to the top when it changes.
    query: SharedString,
}
