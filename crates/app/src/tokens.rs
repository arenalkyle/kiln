//! Kiln design tokens. Colour, type and radius live in `theme.json`, which replaces the stock
//! gpui-component themes; spacing, targets and motion timings are here.

// Screens take these up in 9B.2.
#![allow(dead_code)]

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Pixels, px};
use gpui_component::{Theme, ThemeSet};

const THEMES: &str = include_str!("theme.json");

/// Spacing scale.
pub mod space {
    use super::{Pixels, px};

    pub const XXS: Pixels = px(2.0);
    pub const XS: Pixels = px(4.0);
    pub const SM: Pixels = px(8.0);
    pub const MD: Pixels = px(12.0);
    pub const LG: Pixels = px(16.0);
    pub const XL: Pixels = px(24.0);
    /// Least gap between a destructive action and a common one (Fitts's law).
    pub const DESTRUCTIVE: Pixels = XL;
}

/// Type scale. The base size (14) and mono size (13) are in `theme.json`.
pub mod text {
    use super::{Pixels, px};

    pub const CAPTION: Pixels = px(11.0);
    pub const SMALL: Pixels = px(12.0);
    pub const BODY: Pixels = px(14.0);
    pub const TITLE: Pixels = px(16.0);
    pub const HEADING: Pixels = px(20.0);
}

/// Corner radius; `MD` and `LG` match `radius` and `radius.lg` in `theme.json`.
pub mod radius {
    use super::{Pixels, px};

    pub const SM: Pixels = px(4.0);
    pub const MD: Pixels = px(6.0);
    pub const LG: Pixels = px(10.0);
}

/// Least size of a clickable area (Fitts's law); may be larger than the visible control.
pub const HIT_TARGET: Pixels = px(28.0);

pub mod motion {
    use super::Duration;

    pub const FAST: Duration = Duration::from_millis(120);
    pub const NORMAL: Duration = Duration::from_millis(200);
    pub const SLOW: Duration = Duration::from_millis(320);
    /// One confirming pulse.
    pub const PULSE: Duration = Duration::from_millis(360);
    /// Delay between one staged element and the next.
    pub const STAGGER: Duration = Duration::from_millis(60);
    /// Work that takes longer than this shows a busy indicator (well inside [`DOHERTY`]).
    pub const BUSY_AFTER: Duration = Duration::from_millis(150);
    /// Every input gets a response within this (Doherty threshold).
    pub const DOHERTY: Duration = Duration::from_millis(400);
}

/// Opacity of what is not the focus (stage the focus).
pub const QUIET_OPACITY: f32 = 0.55;

fn themes() -> ThemeSet {
    serde_json::from_str(THEMES).expect("theme.json is valid")
}

/// Makes the Kiln themes the ones `Theme::change` loads, and sets the component motion timings.
/// Call after `gpui_component::init`.
pub fn init(cx: &mut App) {
    let mode = Theme::global(cx).mode;
    Theme::update(cx, |theme| {
        for config in themes().themes {
            let config = Rc::new(config);
            if config.mode.is_dark() {
                theme.dark_theme = config;
            } else {
                theme.light_theme = config;
            }
        }
        theme.motion.duration_fast = motion::FAST;
        theme.motion.duration_normal = motion::NORMAL;
        theme.motion.duration_slow = motion::SLOW;
    });
    Theme::change(mode, None, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Hsla, Rgba};
    use gpui_component::ThemeMode;

    #[gpui::test]
    fn kiln_themes_replace_the_stock_ones(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            init(cx);
            for (mode, name) in [
                (ThemeMode::Dark, "Kiln Dark"),
                (ThemeMode::Light, "Kiln Light"),
            ] {
                Theme::change(mode, None, cx);
                let theme = Theme::global(cx);
                assert_eq!(theme.theme_name(), name);
                assert_eq!(theme.font_size, text::BODY);
                assert_eq!((theme.radius, theme.radius_lg), (radius::MD, radius::LG));
            }
        });
    }

    fn luminance(colour: Hsla) -> f32 {
        let c = Rgba::from(colour);
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[gpui::test]
    fn text_colours_are_readable(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            init(cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                let t = Theme::global(cx);
                let pairs = [
                    ("text", t.foreground, t.background),
                    ("sidebar text", t.foreground, t.sidebar),
                    ("muted", t.muted_foreground, t.background),
                    ("muted on sidebar", t.muted_foreground, t.sidebar),
                    ("primary label", t.primary_foreground, t.primary),
                    ("primary text", t.primary, t.sidebar),
                    ("danger text", t.danger, t.background),
                    ("warning text", t.warning, t.sidebar),
                    ("success text", t.success, t.background),
                    ("info text", t.info, t.background),
                ];
                for (what, fg, bg) in pairs {
                    let ratio = contrast(fg, bg);
                    assert!(ratio >= 4.5, "{mode:?} {what}: {ratio:.2}");
                }
            }
        });
    }

    #[test]
    fn motion_stays_inside_the_doherty_threshold() {
        for d in [
            motion::FAST,
            motion::NORMAL,
            motion::SLOW,
            motion::PULSE,
            motion::BUSY_AFTER,
        ] {
            assert!(d < motion::DOHERTY, "{d:?}");
        }
    }
}
