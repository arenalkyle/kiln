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
    ("icons/check.svg", icon!(r#"<path d="M20 6 9 17l-5-5"/>"#)),
    ("icons/minus.svg", icon!(r#"<path d="M5 12h14"/>"#)),
    (
        "icons/chevron-right.svg",
        icon!(r#"<path d="m9 18 6-6-6-6"/>"#),
    ),
    (
        "icons/chevron-down.svg",
        icon!(r#"<path d="m6 9 6 6 6-6"/>"#),
    ),
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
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
            IconName::Minus,
            IconName::ChevronRight,
            IconName::ChevronDown,
        ] {
            let path = icon.path();
            assert!(Assets.load(&path).unwrap().is_some(), "{path}");
        }
    }
}
