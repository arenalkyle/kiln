//! `ui.json`: small UI state kept in local app data (docs/FORMATS.md, "UI state file").
//! Currently the ticket sidebar's width and collapsed flag. Never holds anything that only
//! lives here and matters: losing the file resets the sidebar to its defaults.

use std::fs;

use serde_json::{Value, json};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::settings::write_atomic;

/// Current `ui.json` format version.
pub const UI_STATE_VERSION: u64 = 1;
pub const SIDEBAR_MIN_WIDTH: f32 = 200.0;
pub const SIDEBAR_MAX_WIDTH: f32 = 640.0;
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SidebarState {
    pub collapsed: bool,
    pub width: f32,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self {
            collapsed: false,
            width: SIDEBAR_DEFAULT_WIDTH,
        }
    }
}

/// Keeps a width inside the allowed range; non-finite values give the default.
pub fn clamp_sidebar_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
    } else {
        SIDEBAR_DEFAULT_WIDTH
    }
}

impl SidebarState {
    /// Reads the saved state. A missing, unreadable or unknown-version file gives the defaults.
    pub fn load(dirs: &Dirs) -> Self {
        let Ok(text) = fs::read_to_string(dirs.ui_state_file()) else {
            return Self::default();
        };
        Self::from_json(&text).unwrap_or_default()
    }

    fn from_json(text: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(text).ok()?;
        if v.get("version")?.as_u64()? != UI_STATE_VERSION {
            return None;
        }
        let s = v.get("sidebar")?;
        let d = Self::default();
        Some(Self {
            collapsed: s
                .get("collapsed")
                .and_then(Value::as_bool)
                .unwrap_or(d.collapsed),
            width: s
                .get("width")
                .and_then(Value::as_f64)
                .map_or(d.width, |w| clamp_sidebar_width(w as f32)),
        })
    }

    /// Writes the state atomically, keeping any other keys already in the file.
    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        let path = dirs.ui_state_file();
        let mut doc = fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(|v| v.get("version").and_then(Value::as_u64) == Some(UI_STATE_VERSION))
            .unwrap_or_else(|| json!({}));
        doc["version"] = json!(UI_STATE_VERSION);
        doc["sidebar"] = json!({
            "collapsed": self.collapsed,
            "width": f64::from(clamp_sidebar_width(self.width)),
        });
        let text = serde_json::to_string_pretty(&doc).map_err(|e| Error::Serialize {
            what: "ui state",
            message: e.to_string(),
        })?;
        write_atomic(&path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> (tempfile::TempDir, Dirs) {
        let t = tempfile::tempdir().unwrap();
        let d = Dirs::new(t.path().join("c"), t.path().join("d"));
        (t, d)
    }

    #[test]
    fn missing_file_gives_defaults() {
        let (_t, d) = dirs();
        assert_eq!(SidebarState::load(&d), SidebarState::default());
    }

    #[test]
    fn round_trips_and_clamps() {
        let (_t, d) = dirs();
        SidebarState {
            collapsed: true,
            width: 350.0,
        }
        .save(&d)
        .unwrap();
        let s = SidebarState::load(&d);
        assert!(s.collapsed);
        assert_eq!(s.width, 350.0);
        SidebarState {
            collapsed: false,
            width: 5000.0,
        }
        .save(&d)
        .unwrap();
        assert_eq!(SidebarState::load(&d).width, SIDEBAR_MAX_WIDTH);
    }

    #[test]
    fn unknown_version_and_garbage_give_defaults_and_unknown_keys_survive() {
        let (_t, d) = dirs();
        fs::create_dir_all(d.data_dir()).unwrap();
        fs::write(
            d.ui_state_file(),
            r#"{"version":9,"sidebar":{"width":400}}"#,
        )
        .unwrap();
        assert_eq!(SidebarState::load(&d), SidebarState::default());
        fs::write(d.ui_state_file(), "not json").unwrap();
        assert_eq!(SidebarState::load(&d), SidebarState::default());
        fs::write(d.ui_state_file(), r#"{"version":1,"future":{"a":1}}"#).unwrap();
        SidebarState::default().save(&d).unwrap();
        let v: Value =
            serde_json::from_str(&fs::read_to_string(d.ui_state_file()).unwrap()).unwrap();
        assert_eq!(v["future"]["a"], 1);
    }
}
