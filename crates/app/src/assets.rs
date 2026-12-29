//! The few icons Kiln draws (its own and those inside gpui-component's checkboxes), embedded so
//! that no icon bundle is needed. An icon without an entry here renders blank.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

macro_rules! icon {
    ($body:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" "#,
            r#"stroke="currentColor" stroke-width="2" stroke-linecap="round" "#,
            r#"stroke-linejoin="round">"#,
            $body,
            "</svg>"
        )
    };
}

const ICONS: &[(&str, &str)] = &[
    (
        "icons/pin.svg",
        icon!(r#"<path d="M12 17v5"/><path d="M9 3h6l-1 7 3 3v2H7v-2l3-3z"/>"#),
    ),
    (
        "icons/maximize.svg",
        icon!(
            r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#
        ),
    ),
    (
        "icons/ghost.svg",
        icon!(
            r#"<path d="M15 10v1"/><path d="M7.528 20.472a1.6 1.6 0 0 1 2.277 0l1.057 1.056a1.6 1.6 0 0 0 2.276 0l1.057-1.056a1.6 1.6 0 0 1 2.277 0l1.114 1.114a1.4 1.4 0 0 0 2.414-1V10a8 8 0 0 0-16 0v10.586a1.4 1.4 0 0 0 2.414 1z"/><path d="M9 10v1"/>"#
        ),
    ),
    (
        "icons/sparkle.svg",
        icon!(
            r#"<path d="M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594z"/>"#
        ),
    ),
    (
        "icons/loader-circle.svg",
        icon!(r#"<path d="M21 12a9 9 0 1 1-6.219-8.56"/>"#),
    ),
    (
        "icons/file.svg",
        icon!(
            r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>"#
        ),
    ),
    (
        "icons/diff.svg",
        icon!(r#"<path d="M12 4v10"/><path d="M7 9h10"/><path d="M7 20h10"/>"#),
    ),
    (
        "icons/book-open.svg",
        icon!(
            r#"<path d="M12 7v13"/><path d="M3 5h6a3 3 0 0 1 3 3 3 3 0 0 1 3-3h6v13h-7a2 2 0 0 0-2 2 2 2 0 0 0-2-2H3z"/>"#
        ),
    ),
    (
        "icons/triangle-alert.svg",
        icon!(
            r#"<path d="m21.7 18-8-14a2 2 0 0 0-3.4 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.7-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
        ),
    ),
    (
        "icons/inbox.svg",
        icon!(
            r#"<path d="M22 12h-6l-2 3h-4l-2-3H2"/><path d="M5.5 5 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.5-7a2 2 0 0 0-1.8-1H7.3a2 2 0 0 0-1.8 1z"/>"#
        ),
    ),
    (
        "icons/id-card.svg",
        icon!(
            r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M7 10h10"/><path d="M7 14h6"/>"#
        ),
    ),
    (
        "icons/globe.svg",
        icon!(
            r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3a14 14 0 0 1 0 18 14 14 0 0 1 0-18"/>"#
        ),
    ),
    (
        "icons/square-terminal.svg",
        icon!(
            r#"<path d="m7 11 2-2-2-2"/><path d="M11 13h4"/><rect x="3" y="3" width="18" height="18" rx="2"/>"#
        ),
    ),
    (
        "icons/search.svg",
        icon!(r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-4-4"/>"#),
    ),
    (
        "icons/rotate-cw.svg",
        icon!(
            r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#
        ),
    ),
    (
        "icons/history.svg",
        icon!(
            r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/>"#
        ),
    ),
    (
        "icons/file-diff.svg",
        icon!(
            r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z"/><path d="M9 10h6"/><path d="M12 7v6"/><path d="M9 17h6"/>"#
        ),
    ),
    (
        "icons/ticket.svg",
        icon!(
            r#"<path d="M2 9a3 3 0 0 1 0 6v2a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-2a3 3 0 0 1 0-6V7a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2Z"/><path d="M13 5v2"/><path d="M13 17v2"/><path d="M13 11v2"/>"#
        ),
    ),
    (
        "icons/list-todo.svg",
        icon!(
            r#"<rect x="3" y="5" width="6" height="6" rx="1"/><path d="m3 17 2 2 4-4"/><path d="M13 6h8"/><path d="M13 12h8"/><path d="M13 18h8"/>"#
        ),
    ),
    (
        "icons/settings.svg",
        icon!(
            r#"<path d="M20 7h-9"/><path d="M14 17H5"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/>"#
        ),
    ),
    (
        "icons/bell.svg",
        icon!(
            r#"<path d="M10.27 21a2 2 0 0 0 3.46 0"/><path d="M3.26 15.33A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.67C19.41 13.96 18 12.5 18 8A6 6 0 0 0 6 8c0 4.5-1.41 5.96-2.74 7.33"/>"#
        ),
    ),
    (
        "icons/bell-off.svg",
        icon!(
            r#"<path d="M10.27 21a2 2 0 0 0 3.46 0"/><path d="M17 17H4a1 1 0 0 1-.74-1.67C4.59 13.96 6 12.5 6 8a6 6 0 0 1 .26-1.74"/><path d="m2 2 20 20"/><path d="M8.67 3.01A6 6 0 0 1 18 8c0 2.69.77 4.65 1.71 6.05"/>"#
        ),
    ),
    (
        "icons/hand.svg",
        icon!(
            r#"<path d="M18 11V6a2 2 0 0 0-4 0"/><path d="M14 10V4a2 2 0 0 0-4 0v2"/><path d="M10 10.5V6a2 2 0 0 0-4 0v8"/><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"/>"#
        ),
    ),
    (
        "icons/send.svg",
        icon!(r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#),
    ),
    (
        "icons/trash.svg",
        icon!(
            r#"<path d="M3 6h18"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#
        ),
    ),
    ("icons/check.svg", icon!(r#"<path d="M20 6 9 17l-5-5"/>"#)),
    (
        "icons/circle.svg",
        icon!(r#"<circle cx="12" cy="12" r="9"/>"#),
    ),
    (
        "icons/lock.svg",
        icon!(
            r#"<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#
        ),
    ),
    (
        "icons/git-pull-request.svg",
        icon!(
            r#"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M13 6h3a2 2 0 0 1 2 2v7"/><path d="M6 9v12"/>"#
        ),
    ),
    (
        "icons/chevron-up.svg",
        icon!(r#"<path d="m18 15-6-6-6 6"/>"#),
    ),
    (
        "icons/close.svg",
        icon!(r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#),
    ),
    (
        "icons/clock.svg",
        icon!(r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#),
    ),
    ("icons/minus.svg", icon!(r#"<path d="M5 12h14"/>"#)),
    (
        "icons/arrow-down.svg",
        icon!(r#"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"#),
    ),
    (
        "icons/chevron-right.svg",
        icon!(r#"<path d="m9 18 6-6-6-6"/>"#),
    ),
    (
        "icons/chevron-down.svg",
        icon!(r#"<path d="m6 9 6 6 6-6"/>"#),
    ),
    (
        "icons/external-link.svg",
        icon!(
            r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
        ),
    ),
    (
        "icons/network.svg",
        icon!(
            r#"<rect x="9" y="2" width="6" height="6" rx="1"/><rect x="2" y="16" width="6" height="6" rx="1"/><rect x="16" y="16" width="6" height="6" rx="1"/><path d="M5 16v-4h14v4"/><path d="M12 12V8"/>"#
        ),
    ),
    (
        "icons/window-close.svg",
        icon!(r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#),
    ),
    (
        "icons/window-maximize.svg",
        icon!(r#"<rect x="4" y="4" width="16" height="16" rx="2"/>"#),
    ),
    (
        "icons/window-minimize.svg",
        icon!(r#"<path d="M5 12h14"/>"#),
    ),
    (
        "icons/window-restore.svg",
        icon!(
            r#"<rect x="3" y="8" width="13" height="13" rx="2"/><path d="M8 4h11a2 2 0 0 1 2 2v11"/>"#
        ),
    ),
];

/// The app icon, shown on the empty and first-run screens.
pub const LOGO: &str = "logo/kiln.png";

/// Ghosts: the title bar button.
pub const GHOST_ICON: &str = "icons/ghost.svg";
/// Claude: the Session bar and the Claude start button.
pub const CLAUDE_ICON: &str = "icons/sparkle.svg";
/// A working Ticket or Claude in the Ghosts Tree.
pub const WORKING_ICON: &str = "icons/loader-circle.svg";

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO {
            let png = include_bytes!("../../../assets/icons/hicolor/256x256/apps/kiln.png");
            return Ok(Some(Cow::Borrowed(png)));
        }
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, svg)| Cow::Borrowed(svg.as_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::{IconName, IconNamed};

    #[test]
    fn every_icon_kiln_draws_is_embedded() {
        for icon in [
            IconName::Check,
            IconName::Close,
            IconName::Minus,
            IconName::ArrowDown,
            IconName::ChevronRight,
            IconName::ChevronDown,
            IconName::ChevronUp,
            IconName::ExternalLink,
            IconName::WindowClose,
            IconName::WindowMaximize,
            IconName::WindowMinimize,
            IconName::WindowRestore,
        ] {
            let path = icon.path();
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
        for path in [
            "file",
            "diff",
            "book-open",
            "globe",
            "clock",
            "bell",
            "bell-off",
        ] {
            let path = format!("icons/{path}.svg");
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
    }

    #[test]
    fn ghosts_claude_and_working_have_their_own_icons() {
        let icons = [GHOST_ICON, CLAUDE_ICON, WORKING_ICON];
        for (i, path) in icons.iter().enumerate() {
            assert_ne!(*path, "icons/asterisk.svg");
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
            assert!(!icons[..i].contains(path), "{path} is shared");
        }
        assert!(Assets.load("icons/asterisk.svg").unwrap().is_none());
    }
}
