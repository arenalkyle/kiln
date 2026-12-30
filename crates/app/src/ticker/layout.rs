use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, IntoElement, Pixels, SharedString, canvas, div,
    prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{Icon, Sizable as _};
use kiln_core::session::Binding;
use kiln_core::settings::{DEFAULT_STATUS_BAR_TEXT, STATUS_BAR_TEXT_MAX, STATUS_BAR_TEXT_MIN};

use super::{Focused, STRIP, Ticker};
use crate::app::DIVIDER_STRETCH;
use crate::motion::rubber_clamp;
use crate::status_bar_model::{Group, Segment, fit};
use crate::terminal_area::doc_target;
use crate::ticker_model::CardButton;
use crate::tokens::{HIT_TARGET, space};

/// Longest a Ticket name may get.
const PLACE_MAX: f32 = 220.0;

/// Height of the strip: a row of buttons as tall as the hit target, and its border.
pub(super) const STRIP_HEIGHT: f32 = 32.0;
/// Least room between the card panel and the ends of the strip.
pub(super) const PANEL_MARGIN: f32 = 8.0;
/// Estimated width of one character of the bar's text, for deciding what fits.
pub(super) const CHAR_WIDTH: f32 = 6.2;
pub(super) const METER_WIDTH: f32 = 72.0;
pub(super) const ICON_WIDTH: f32 = 16.0;

/// The focused terminal's buttons at the left of the bar, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Ticket,
    Link,
    DocSource,
    Doc,
    /// What all Sessions left running; not about the focused terminal.
    Running,
}

impl Place {
    /// See [`status_bar_model::SegmentKey::priority`]. The buttons are the only way to their
    /// actions, so they outlast the usage figures.
    pub(super) fn priority(self) -> u8 {
        match self {
            Self::Doc => 210,
            Self::Running => 207,
            Self::Ticket => 206,
            Self::DocSource => 205,
            Self::Link => 204,
        }
    }
}

/// Records where the parent, which must be `relative()`, was painted.
pub(crate) fn measure(
    bounds: &Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>,
    key: SharedString,
) -> impl IntoElement {
    let bounds = bounds.clone();
    canvas(
        move |b, _, _| {
            bounds.borrow_mut().insert(key, b);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// How far from the strip's left edge a panel opened from a chip at `chip` starts: under its
/// left edge, pulled back so that it stays inside the strip.
pub(super) fn panel_left(chip: f32, strip_left: f32, strip_width: f32, panel_width: f32) -> f32 {
    let most = (strip_width - panel_width - PANEL_MARGIN).max(PANEL_MARGIN);
    (chip - strip_left).clamp(PANEL_MARGIN, most)
}

pub(super) fn fit_fresh(widths: &[(u8, f32)], compact: f32, available: f32) -> (bool, Vec<bool>) {
    let full = fit(widths, available);
    if full.iter().all(|shown| *shown) {
        return (false, full);
    }
    let mut widths = widths.to_vec();
    if let Some(last) = widths.last_mut() {
        last.1 = compact;
    }
    (true, fit(&widths, available))
}

/// The text of one of the focused terminal's buttons, `None` when it is not there.
pub(super) fn place_label(place: Place, f: &Focused) -> Option<String> {
    let header = &f.header;
    let bound = f
        .session
        .as_ref()
        .filter(|(_, binding, _)| doc_target(binding).is_some());
    match place {
        Place::Running => None,
        Place::Ticket => bound.map(|(.., name)| name.clone()),
        Place::Link => bound.and_then(|(_, binding, _)| match binding {
            Binding::External { url, .. } if crate::markdown::safe_url(url) => {
                Some("Open link".to_owned())
            }
            _ => None,
        }),
        Place::DocSource => bound
            .and(header.html_doc.as_ref())
            .map(|_| "Open as file".to_owned()),
        Place::Doc => bound.map(|_| {
            if header.has_doc {
                "Working Doc".to_owned()
            } else {
                "Create Working Doc".to_owned()
            }
        }),
    }
}

pub(super) fn scale(size: u32) -> f32 {
    #[allow(clippy::cast_precision_loss, reason = "a text size")]
    let size = size as f32;
    size / DEFAULT_STATUS_BAR_TEXT as f32
}

pub fn strip_height(text: u32) -> f32 {
    STRIP_HEIGHT * scale(text)
}

pub fn meter_width(text: u32) -> f32 {
    METER_WIDTH * scale(text)
}

pub(super) fn text_for_height(height: f32) -> u32 {
    let size = height * DEFAULT_STATUS_BAR_TEXT as f32 / STRIP_HEIGHT;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to a text size before the cast"
    )]
    let size = size
        .round()
        .clamp(STATUS_BAR_TEXT_MIN as f32, STATUS_BAR_TEXT_MAX as f32) as u32;
    size
}

pub(super) fn stretch(height: f32) -> f32 {
    let (min, max) = (
        strip_height(STATUS_BAR_TEXT_MIN),
        strip_height(STATUS_BAR_TEXT_MAX),
    );
    rubber_clamp(height, min, max, DIVIDER_STRETCH) - height.clamp(min, max)
}

pub(crate) fn button_height(size: u32) -> Pixels {
    HIT_TARGET * scale(size).max(1.0)
}

pub(super) fn icon_side(size: u32) -> Pixels {
    px(ICON_WIDTH * scale(size))
}

pub(crate) fn bar_content(size: u32, icon: Option<Icon>, label: Option<SharedString>) -> Div {
    #[allow(clippy::cast_precision_loss, reason = "a text size")]
    let text = px(size as f32);
    div()
        .flex()
        .items_center()
        .gap(space::XS)
        .min_w_0()
        .whitespace_nowrap()
        .text_size(text)
        .children(icon.map(|icon| icon.size(icon_side(size))))
        .children(label.map(|label| {
            div()
                .min_w_0()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label)
        }))
}

pub(super) fn text_width(text: &str, size: u32) -> f32 {
    // Display-sized counts.
    #[allow(clippy::cast_precision_loss)]
    let chars = text.chars().count() as f32;
    chars * CHAR_WIDTH * scale(size)
}

/// At `let mut places: Vec<(Place, String)> = …`: What fits beside the card button, from the
/// width the bar had when last painted.
pub(super) fn places(focused: Option<&Focused>, running: Option<String>) -> Vec<(Place, String)> {
    let mut places: Vec<(Place, String)> = focused.map_or_else(Vec::new, |f| {
        [Place::Ticket, Place::Link, Place::DocSource, Place::Doc]
            .into_iter()
            .filter_map(|p| Some((p, place_label(p, f)?)))
            .collect()
    });
    places.extend(running.map(|label| (Place::Running, label)));
    places
}

pub(super) fn place_widths(
    places: &[(Place, String)],
    size: u32,
    gap: f32,
) -> impl Iterator<Item = (u8, f32)> {
    places.iter().map(move |(p, text)| {
        let width = (text_width(text, size) + 2.0 * gap).min(PLACE_MAX * scale(size));
        (p.priority(), width + gap)
    })
}

impl Ticker {
    pub(super) fn room(
        &self,
        segments: &[Segment],
        card: &CardButton,
        size: u32,
        height: f32,
        gap: f32,
    ) -> f32 {
        let mut groups: Vec<Group> = segments.iter().map(|s| s.key.group()).collect();
        groups.dedup();
        #[allow(clippy::cast_precision_loss)]
        let rules = groups.len().saturating_sub(1) as f32 * (gap + 1.0);
        let width = self
            .bounds
            .borrow()
            .get(STRIP)
            .map_or(f32::MAX, |b| b.size.width.as_f32());
        let button_width = card.text.as_ref().map_or(height, |t| {
            text_width(t, size) + icon_side(size).as_f32() + 4.0 * gap
        });
        width - (button_width + gap) - 3.0 * gap - rules
    }

    pub(super) fn place_buttons(
        &self,
        places: Vec<(Place, String)>,
        place_shown: &[bool],
        focused: Option<&Focused>,
        size: u32,
    ) -> (Option<String>, Vec<AnyElement>) {
        let mut running = None;
        let mut left: Vec<AnyElement> = Vec::new();
        for ((place, label), shown) in places.into_iter().zip(place_shown) {
            match focused {
                _ if !*shown => {}
                _ if place == Place::Running => running = Some(label),
                Some(f) => left.push(self.render_place(place, label, f, size)),
                None => {}
            }
        }
        (running, left)
    }

    /// At `if old.is_none_or(|o| o.size.width != …`: What fits was decided with the old width: draw
    /// again.
    pub(super) fn measure_strip(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let strip_bounds = self.bounds.clone();
        let view = cx.entity().downgrade();
        canvas(
            move |b, window, _| {
                let old = strip_bounds.borrow_mut().insert(STRIP.into(), b);
                if old.is_none_or(|o| o.size != b.size) {
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top(px(-1.0))
        .bottom_0()
        .left_0()
        .w_full()
    }

    /// A button with an action of the focused terminal's Session. The folder and branch are on
    /// the line above the terminal.
    pub(super) fn render_place(
        &self,
        place: Place,
        label: String,
        f: &Focused,
        size: u32,
    ) -> AnyElement {
        let id = f.id.0;
        let key = SharedString::from(format!("status-{place:?}-{id}"));
        let button = Button::new(key)
            .xsmall()
            .h(button_height(size))
            .max_w(px(PLACE_MAX * scale(size)));
        let button = if place == Place::Doc {
            button.outline()
        } else {
            button.ghost()
        };
        let binding = f.session.as_ref().map(|(_, binding, _)| binding.clone());
        let html = f.header.html_doc.clone();
        let window_id = self.window;
        let area = self.area.clone();
        let label = SharedString::from(label);
        button
            .child(bar_content(size, None, Some(label.clone())))
            .accessibility_label(label)
            .on_click(move |_: &ClickEvent, _, cx| {
                let Some(binding) = binding.clone() else {
                    return;
                };
                let html = html.clone();
                if let (Place::Link, Binding::External { url, .. }) = (place, &binding) {
                    return cx.open_url(url);
                }
                area.update(cx, |a, acx| match place {
                    Place::Ticket => match &binding {
                        Binding::Ticket(ticket) => a.open_ticket(ticket, acx),
                        Binding::External { id, url } => {
                            if let Err(e) = a.open_external_stub(id, url) {
                                a.set_error(format!("Stub: {e}"), acx);
                            }
                        }
                        Binding::Scratch => {}
                    },
                    Place::DocSource => {
                        if let Some(path) = &html
                            && let Err(e) = a.open_file(path, acx)
                        {
                            a.set_error(format!("Working Doc: {e}"), acx);
                        }
                    }
                    Place::Doc => {
                        if let Some(target) = doc_target(&binding)
                            && let Err(e) = a.open_working_doc(window_id, &target, true, acx)
                        {
                            a.set_error(format!("Working Doc: {e}"), acx);
                        }
                    }
                    Place::Link | Place::Running => {}
                });
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards_panel::PANEL_WIDTH;
    use crate::status_bar_model::{self, Level, SegmentKey};
    use crate::ticker::usage::{rules_within, segment_width};
    use kiln_core::time::OffsetDateTime;
    use kiln_core::usage::UsageReport;

    /// At `assert_eq!(panel_left(250.0, 200.0, 300.0, …`: A strip narrower than the panel keeps the
    /// margin.
    #[test]
    fn the_panel_starts_under_its_chip_and_stays_inside_the_strip() {
        assert_eq!(panel_left(300.0, 200.0, 1000.0, PANEL_WIDTH), 100.0);
        assert_eq!(panel_left(200.0, 200.0, 1000.0, PANEL_WIDTH), PANEL_MARGIN);
        assert_eq!(
            panel_left(1100.0, 200.0, 1000.0, PANEL_WIDTH),
            1000.0 - PANEL_WIDTH - PANEL_MARGIN
        );
        assert_eq!(panel_left(250.0, 200.0, 300.0, PANEL_WIDTH), PANEL_MARGIN);
    }

    #[test]
    fn the_fresh_button_shrinks_before_anything_hides() {
        let widths = [(110, 100.0), (10, 100.0), (100, 120.0)];
        assert_eq!(
            fit_fresh(&widths, 60.0, 400.0),
            (false, vec![true, true, true])
        );
        assert_eq!(
            fit_fresh(&widths, 60.0, 300.0),
            (true, vec![true, true, true])
        );
        assert_eq!(
            fit_fresh(&widths, 60.0, 150.0),
            (true, vec![true, false, false])
        );
    }

    /// The three token counts are one segment with its two rules, so they fit or go together.
    #[test]
    fn the_token_counts_take_their_rules_and_go_together() {
        let report = UsageReport {
            total: kiln_core::usage::Periods {
                today: kiln_core::usage::Tokens {
                    input: 100,
                    output: 1200,
                    cache_read: 900,
                    cache_creation: 0,
                },
                ..Default::default()
            },
            ..UsageReport::default()
        };
        let segments = status_bar_model::segments(&report, None, OffsetDateTime::UNIX_EPOCH);
        let [tokens] = &segments[..] else {
            panic!("{segments:?}");
        };
        assert_eq!(rules_within(tokens), 2);
        let mut bare = tokens.clone();
        bare.key = SegmentKey::Models;
        let rules = 2.0 * (1.0 + space::XS.as_f32());
        assert_eq!(segment_width(tokens, 12), segment_width(&bare, 12) + rules);
        let item = [(tokens.key.priority(), segment_width(tokens, 12))];
        assert_eq!(fit(&item, segment_width(tokens, 12)), [true]);
        assert_eq!(fit(&item, segment_width(tokens, 12) - 1.0), [false]);
    }

    #[test]
    fn the_strip_and_meters_grow_with_the_text() {
        assert!((strip_height(11) - 29.333).abs() < 0.001);
        assert_eq!(strip_height(12), 32.0);
        assert_eq!(strip_height(15), 40.0);
        assert_eq!(strip_height(18), 48.0);
    }

    #[test]
    fn the_limit_bars_are_72_px_at_the_default_size() {
        assert_eq!([11, 12, 15, 18].map(meter_width), [66.0, 72.0, 90.0, 108.0]);
    }

    #[test]
    fn a_drag_snaps_to_whole_text_sizes_and_stops_at_the_limits() {
        let heights = [strip_height(10), strip_height(40), 38.0, 39.0];
        assert_eq!(heights.map(text_for_height), [11, 18, 14, 15]);
    }

    #[test]
    fn a_bigger_bar_drops_items_in_the_same_order() {
        let segment = |key, text: &str, meter| Segment {
            key,
            parts: vec![status_bar_model::Part {
                text: text.to_owned(),
                tooltip: None,
                model: None,
            }],
            meter,
            level: Level::Normal,
            reset: None,
            colour: None,
        };
        let segments = [
            segment(SegmentKey::FiveHour, "5h 93%", Some(93)),
            segment(SegmentKey::SevenDay, "7d 41%", Some(41)),
            segment(SegmentKey::Context, "context 78%", None),
            segment(SegmentKey::Cache, "cache 42m", None),
            segment(SegmentKey::CostToday, "$3.10 today", None),
            segment(SegmentKey::Lines, "+156 -23", None),
        ];
        let shown = |size| {
            let widths: Vec<(u8, f32)> = segments
                .iter()
                .map(|s| (s.key.priority(), segment_width(s, size)))
                .collect();
            segments
                .iter()
                .zip(fit(&widths, 420.0))
                .filter_map(|(s, shown)| shown.then_some(s.key))
                .collect::<Vec<_>>()
        };
        let (small, big) = (shown(11), shown(18));
        assert!(big.len() < small.len(), "{small:?} {big:?}");
        assert!(
            big.iter().all(|key| small.contains(key)),
            "{small:?} {big:?}"
        );
        assert!(small.contains(&SegmentKey::FiveHour));
        assert!(big.contains(&SegmentKey::FiveHour));
    }
}
