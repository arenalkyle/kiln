use gpui::{App, Context, Window, px};

use super::registry::{self, SECTIONS};
use super::{SettingsView, preview};

impl SettingsView {
    pub fn listed_keys(&self, cx: &App) -> Vec<&'static str> {
        self.listed(cx)
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .map(|(row, _)| row.key)
            .collect()
    }

    pub fn unsaved_count(&self, cx: &App) -> usize {
        self.unsaved(cx)
    }

    pub fn asking(&self) -> bool {
        self.saving.asking
    }

    pub fn footer_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.saving.footer.get()
    }

    /// The scrolled area of the rows.
    pub fn content_bounds(&self) -> gpui::Bounds<gpui::Pixels> {
        self.scroll.bounds()
    }

    pub fn scrolled_by(&self) -> gpui::Pixels {
        self.scroll.offset().y
    }

    pub fn scroll_to_y(&self, y: gpui::Pixels) {
        self.scroll.set_offset(gpui::point(px(0.0), y));
    }

    pub fn focus_row(&self, key: &str, window: &mut Window, cx: &mut App) {
        window.focus(&self.preview.rows[key], cx);
    }

    pub fn row_has_focus(&self, key: &str, window: &Window, cx: &App) -> bool {
        self.preview.rows[key].contains_focused(window, cx)
    }

    /// Where the row is on screen.
    pub fn row_bounds(&self, key: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
        let i = SECTIONS
            .iter()
            .find_map(|s| s.shown().position(|(row, _)| row.key == key))?;
        self.scroll.bounds_for_item(i + 1)
    }

    /// As the pointer over the row would, for screenshots, which take the focus away.
    pub fn point_at(&mut self, key: &str, cx: &mut Context<Self>) {
        self.preview.hovered = registry::shown()
            .find(|(row, _)| row.key == key)
            .map(|(row, _)| row.key);
        cx.notify();
    }

    pub fn previewed(&self) -> Option<&'static str> {
        self.preview.shown()
    }

    /// Whether the previewed setting draws the Ticket sidebar.
    pub fn preview_has_sidebar(&self, cx: &App) -> bool {
        let draft = self.draft(cx);
        registry::shown()
            .find(|(row, _)| Some(row.key) == self.preview.shown())
            .and_then(|(row, _)| preview::picture(row, &draft))
            .is_some_and(|p| p.sidebar.is_some())
    }

    /// The settings as the page shows them.
    pub fn shown_settings(&self, cx: &App) -> kiln_core::Settings {
        self.draft(cx)
    }

    /// Whether the search box has the keyboard, drawn or not.
    pub fn search_is_focused(&self, window: &Window, cx: &App) -> bool {
        use gpui::Focusable;
        self.search.focus_handle(cx).is_focused(window)
    }

    /// Whether the row of `key`, in the section on screen, is inside the scrolled area.
    pub fn is_in_view(&self, key: &str) -> bool {
        SECTIONS
            .iter()
            .find_map(|s| s.shown().position(|(row, _)| row.key == key))
            .and_then(|i| self.scroll.bounds_for_item(i + 1))
            .is_some_and(|item| {
                let area = self.scroll.bounds();
                let top = item.top() + self.scroll.offset().y;
                top >= area.top() && top < area.bottom()
            })
    }
}
