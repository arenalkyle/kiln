use gpui::{App, Window, px};

use super::SettingsView;
use super::registry::SECTIONS;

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
        window.focus(&self.rows[key], cx);
    }

    pub fn row_has_focus(&self, key: &str, window: &Window, cx: &App) -> bool {
        self.rows[key].contains_focused(window, cx)
    }

    /// The settings as the page shows them.
    pub fn shown_settings(&self, cx: &App) -> kiln_core::Settings {
        let mut s = self.baseline.clone();
        for (_, control) in super::registry::shown() {
            (control.store)(self, &mut s, &mut Default::default(), cx);
        }
        s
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
