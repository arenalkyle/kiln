//! Kiln design tokens. Colour, type and radius live in `theme.json`, which replaces the stock
//! gpui-component themes; spacing, targets and motion timings are here.

use std::borrow::Cow;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Hsla, Pixels, WindowAppearance, px};
use gpui_component::{Theme, ThemeMode, ThemeSet, highlighter::HighlightTheme};
use kiln_core::graph::Status;
use kiln_core::settings::ThemeChoice;

use crate::status_bar_model::{Level, Tone};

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

/// The mark of a Session that waits on the user: blue, apart from the warnings' amber.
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

/// The text colour of a section of the status bar. None of the section colours is the amber,
/// red or blue that ask for attention; the levels are the theme's own green, amber and red.
pub fn status_bar(tone: Tone, theme: &Theme) -> Hsla {
    let pick = |dark: u32, light: u32| -> Hsla {
        gpui::rgb(if theme.mode.is_dark() { dark } else { light }).into()
    };
    match tone {
        Tone::Account => theme.foreground,
        Tone::Status => pick(0x00dc_9fe0, 0x008a_3a92),
        Tone::FiveHour => pick(0x005f_d0d6, 0x0000_696e),
        Tone::SevenDay => pick(0x00a9_b1ff, 0x004a_4fb5),
        Tone::Spend => pick(0x00c7_b0a0, 0x0075_594a),
        Tone::Cost => pick(0x00c3_cc74, 0x005c_6310),
        Tone::Tokens => pick(0x00a8_cc85, 0x0047_692a),
        Tone::Cache => pick(0x009f_b3c8, 0x0044_607a),
        Tone::Lines => pick(0x00bd_b29f, 0x006b_6050),
        Tone::Fable => pick(0x00f5_a3d0, 0x00a8_286f),
        Tone::Opus => pick(0x00c4_a0f5, 0x006b_3fb0),
        Tone::Sonnet => pick(0x009a_d9f5, 0x000d_6c8f),
        Tone::Haiku => pick(0x008f_e3bf, 0x000f_7553),
        Tone::OtherModel => theme.muted_foreground,
        Tone::Level(Level::Normal) => theme.success,
        Tone::Level(Level::Warning) => theme.warning,
        Tone::Level(Level::Danger) => theme.danger,
    }
}

/// The colour of a Ticket's status in the graph (60.1). Never without the icon and the word.
pub fn graph_status(status: Status, theme: &Theme) -> Hsla {
    let dark = theme.mode.is_dark();
    let pick = |on_dark: u32, on_light: u32| -> Hsla {
        gpui::rgb(if dark { on_dark } else { on_light }).into()
    };
    match status {
        Status::NotStarted => theme.muted_foreground,
        Status::Working => pick(0x00e8_cf4a, 0x0075_6000),
        Status::NeedsYou => waiting(dark),
        Status::Review => pick(0x00f5_9342, 0x00a3_4a00),
        Status::Failed => theme.danger,
        Status::Done => theme.success,
    }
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
///
/// At `let _ = cx.text_system().add_fonts(fonts());`: A font that fails to load leaves the system
/// one in its place.
///
/// At `let syntax = if config.mode.is_dark()`: Without one the editor keeps the light syntax
/// colours in the dark theme.
///
/// At `style.editor_active_line = …`: A grey wash, so that one value suits both themes.
pub fn init(cx: &mut App) {
    let _ = cx.text_system().add_fonts(fonts());
    let mode = Theme::global(cx).mode;
    Theme::update(cx, |theme| {
        for mut config in themes().themes {
            let syntax = if config.mode.is_dark() {
                HighlightTheme::default_dark()
            } else {
                HighlightTheme::default_light()
            };
            let mut style = syntax.style.clone();
            style.editor_background = None;
            style.editor_foreground = None;
            style.editor_gutter_background = None;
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

/// Shows every window in the theme of Settings `theme`. Terminals stay dark in all of them.
pub fn apply_theme(choice: ThemeChoice, cx: &mut App) {
    let (appearance, mode) = match choice {
        ThemeChoice::System => (None, None),
        ThemeChoice::Light => (Some(WindowAppearance::Light), Some(ThemeMode::Light)),
        ThemeChoice::Dark => (Some(WindowAppearance::Dark), Some(ThemeMode::Dark)),
    };
    cx.set_window_appearance(appearance);
    match mode {
        Some(mode) => Theme::change(mode, None, cx),
        None => Theme::sync_system_appearance(None, cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Hsla, Rgba};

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

    /// At `for (what, c) in [("high", high), ("medium", …`: The panel is painted in the sidebar
    /// colour.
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

    /// At `for bg in [t.background, t.popover]`: The bar, and a chip on it.
    ///
    /// At `for tone in sections`: A washed-out colour does not read as a warning, whatever its hue.
    #[gpui::test]
    fn status_bar_colours_are_readable_and_no_alarm(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            init(cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                let t = Theme::global(cx);
                let dark = mode == ThemeMode::Dark;
                let sections = [
                    Tone::Status,
                    Tone::FiveHour,
                    Tone::SevenDay,
                    Tone::Spend,
                    Tone::Cost,
                    Tone::Tokens,
                    Tone::Cache,
                    Tone::Lines,
                ];
                let models = [
                    Tone::Fable,
                    Tone::Opus,
                    Tone::Sonnet,
                    Tone::Haiku,
                    Tone::OtherModel,
                ];
                for tone in sections.into_iter().chain(models) {
                    let c = status_bar(tone, t);
                    for bg in [t.background, t.popover] {
                        let ratio = contrast(c, bg);
                        assert!(ratio >= 4.5, "{mode:?} {tone:?}: {ratio:.2}");
                    }
                }
                for tone in sections {
                    let c = status_bar(tone, t);
                    for alarm in [t.warning, t.danger, waiting(dark)] {
                        assert!(
                            c.s < 0.35 || hue_apart(c, alarm) >= 20.0,
                            "{mode:?} {tone:?}"
                        );
                    }
                }
            }
        });
    }

    /// At `let colours = …`: All but ANSI black, which programs use as a background.
    #[test]
    fn terminal_colours_are_readable() {
        let c = |v: u32| Hsla::from(gpui::rgb(v));
        let colours = term::ANSI.iter().skip(1).chain([&term::FG]);
        for &fg in colours {
            let ratio = contrast(c(fg), c(term::BG));
            assert!(ratio >= 4.5, "{fg:06x}: {ratio:.2}");
        }
    }

    #[gpui::test]
    fn graph_colours_are_readable_and_apart(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            init(cx);
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                let t = Theme::global(cx);
                let of = |s| graph_status(s, t);
                for status in [
                    Status::NotStarted,
                    Status::Working,
                    Status::NeedsYou,
                    Status::Review,
                    Status::Failed,
                    Status::Done,
                ] {
                    let ratio = contrast(of(status), t.sidebar);
                    assert!(ratio >= 4.5, "{mode:?} {status:?}: {ratio:.2}");
                }
                for (a, b) in [
                    (Status::Working, Status::Review),
                    (Status::Review, Status::Failed),
                    (Status::Working, Status::Done),
                ] {
                    let apart = hue_apart(of(a), of(b));
                    assert!(apart >= 15.0, "{mode:?} {a:?} and {b:?}: {apart:.1}");
                }
            }
        });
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
