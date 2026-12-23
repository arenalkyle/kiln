//! Kiln design tokens. Colour, type and radius live in `theme.json`, which replaces the stock
//! gpui-component themes; spacing, targets and motion timings are here.

use std::borrow::Cow;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Hsla, Pixels, px};
use gpui_component::{Theme, ThemeSet, highlighter::HighlightTheme};

const THEMES: &str = include_str!("theme.json");

/// Spacing scale.
pub mod space {
    use super::{Pixels, px};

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

/// The terminal stays dark in both themes, as in the visual target.
pub mod term {
    pub const BG: u32 = 0x001c_1815;
    pub const FG: u32 = 0x00e9_e2db;
    /// The 16 ANSI colours: black, red, green, yellow, blue, magenta, cyan, white, then bright.
    pub const ANSI: [u32; 16] = [
        0x004a_433d,
        0x00e8_7b6a,
        0x008f_c7a0,
        0x00e6_b655,
        0x007f_b0e0,
        0x00c9_9bd6,
        0x0074_c4bd,
        0x00d5_cdc5,
        0x008a_8078,
        0x00f3_9a88,
        0x00ac_dcba,
        0x00f2_cc7a,
        0x00a3_c8ec,
        0x00dc_b9e6,
        0x0098_d9d3,
        0x00f6_f1ec,
    ];
}

/// The gap between split panes.
pub fn split_line(dark: bool) -> Hsla {
    gpui::rgb(if dark { 0x004a_433d } else { 0x003a_332d }).into()
}

/// The idle alert's red (ring and left edge): a true red, kept apart from the orange accent and
/// from the salmon `danger` colour in both themes.
pub fn alert_red(dark: bool) -> Hsla {
    gpui::rgb(if dark { 0x00ff_3b30 } else { 0x00d0_021b }).into()
}

/// The mark of a Session that waits on the user: blue, apart from the idle alert's red and the
/// warnings' amber.
pub fn waiting(dark: bool) -> Hsla {
    gpui::rgb(if dark { 0x004d_a3ff } else { 0x000b_63c4 }).into()
}

/// Text on [`waiting`].
pub fn on_waiting(dark: bool) -> Hsla {
    gpui::rgb(if dark { 0x0010_1418 } else { 0x00ff_ffff }).into()
}

/// The colour of a High todo (its group heading and the chosen segment of the quick-add
/// selector). Readable on the panel in both themes, like the two below.
pub fn priority_high(dark: bool) -> Hsla {
    gpui::rgb(if dark { 0x00ff_6b5e } else { 0x00b3_261e }).into()
}

/// The colour of a Medium todo: amber, kept apart from the orange accent and from Low.
pub fn priority_medium(dark: bool) -> Hsla {
    gpui::rgb(if dark { 0x00f2_a63d } else { 0x0096_5800 }).into()
}

/// The colour of a Low todo.
pub fn priority_low(dark: bool) -> Hsla {
    gpui::rgb(if dark { 0x00d9_e04a } else { 0x0062_6600 }).into()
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
    #[cfg(test)]
    pub const DOHERTY: Duration = Duration::from_millis(400);
}

/// Opacity of what is not the focus (stage the focus).
pub const QUIET_OPACITY: f32 = 0.55;

macro_rules! font {
    ($name:literal) => {
        Cow::Borrowed(include_bytes!(concat!("../../../assets/fonts/", $name)).as_slice())
    };
}

/// IBM Plex Sans and JetBrains Mono (both OFL), so every platform has the same type.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        font!("IBMPlexSans-Regular.ttf"),
        font!("IBMPlexSans-Medium.ttf"),
        font!("IBMPlexSans-SemiBold.ttf"),
        font!("IBMPlexSans-Bold.ttf"),
        font!("JetBrainsMono-Regular.ttf"),
        font!("JetBrainsMono-Bold.ttf"),
        font!("JetBrainsMono-Italic.ttf"),
        font!("JetBrainsMono-BoldItalic.ttf"),
    ]
}

fn themes() -> ThemeSet {
    serde_json::from_str(THEMES).expect("theme.json is valid")
}

/// Makes the Kiln themes the ones `Theme::change` loads, and sets the component motion timings.
/// Call after `gpui_component::init`.
pub fn init(cx: &mut App) {
    // A font that fails to load leaves the system one in its place.
    let _ = cx.text_system().add_fonts(fonts());
    let mode = Theme::global(cx).mode;
    Theme::update(cx, |theme| {
        for mut config in themes().themes {
            // Without one the editor keeps the light syntax colours in the dark theme.
            let syntax = if config.mode.is_dark() {
                HighlightTheme::default_dark()
            } else {
                HighlightTheme::default_light()
            };
            let mut style = syntax.style.clone();
            // Kiln's own.
            style.editor_background = None;
            style.editor_foreground = None;
            style.editor_gutter_background = None;
            // A grey wash, so that one value suits both themes.
            style.editor_active_line = Some(gpui::rgba(0x8080_8018).into());
            config.highlight = Some(style);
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
                assert_eq!(theme.highlight_theme.appearance, mode);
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

    /// Degrees round the colour wheel between two colours.
    fn hue_apart(a: Hsla, b: Hsla) -> f32 {
        let d = (a.h - b.h).abs() * 360.0;
        d.min(360.0 - d)
    }

    #[gpui::test]
    fn priority_colours_are_readable_and_apart(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            init(cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                let t = Theme::global(cx);
                let dark = mode == ThemeMode::Dark;
                let (high, medium, low) = (
                    priority_high(dark),
                    priority_medium(dark),
                    priority_low(dark),
                );
                // The panel is painted in the sidebar colour.
                for (what, c) in [("high", high), ("medium", medium), ("low", low)] {
                    let ratio = contrast(c, t.sidebar);
                    assert!(ratio >= 4.5, "{mode:?} {what}: {ratio:.2}");
                }
                for (what, a, b, least) in [
                    ("medium and low", medium, low, 25.0),
                    ("high and medium", high, medium, 25.0),
                    ("medium and the accent", medium, t.primary, 12.0),
                ] {
                    let apart = hue_apart(a, b);
                    assert!(apart >= least, "{mode:?} {what}: {apart:.1}");
                }
            }
        });
    }

    #[test]
    fn terminal_colours_are_readable() {
        let c = |v: u32| Hsla::from(gpui::rgb(v));
        // All but ANSI black, which programs use as a background.
        let colours = term::ANSI.iter().skip(1).chain([&term::FG]);
        for &fg in colours {
            let ratio = contrast(c(fg), c(term::BG));
            assert!(ratio >= 4.5, "{fg:06x}: {ratio:.2}");
        }
    }

    #[test]
    fn alert_red_is_red_and_not_the_accent() {
        const ACCENT: u32 = 0x00e8_804a;
        for dark in [true, false] {
            let c = alert_red(dark);
            let rgb = gpui::Rgba::from(c);
            assert!(rgb.r > 0.7 && rgb.g < 0.3 && rgb.b < 0.3, "{dark}: {rgb:?}");
            assert_ne!(c, Hsla::from(gpui::rgb(ACCENT)), "{dark}");
        }
    }

    #[test]
    fn waiting_is_blue_and_its_words_are_readable() {
        for dark in [true, false] {
            let rgb = gpui::Rgba::from(waiting(dark));
            assert!(rgb.b > 0.7 && rgb.r < 0.4, "{dark}: {rgb:?}");
            let ratio = contrast(on_waiting(dark), waiting(dark));
            assert!(ratio >= 4.5, "{dark}: {ratio:.2}");
        }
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
