//! `ui.json`: small UI state kept in local app data (docs/FORMATS.md, "UI state file").
//! The ticket sidebar's and the diff panel's width and collapsed flag, and the open document,
//! diff and File tabs. Never holds anything that only lives here and matters: losing the file resets the
//! panels to their defaults and opens no tabs.

use std::fs;

use serde_json::{Value, json};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::layout::TabSpec;
use crate::settings::write_atomic;

/// Current `ui.json` format version (2 added the diff panel, 3 the open tabs, 4 File tabs).
pub const UI_STATE_VERSION: u64 = 4;
/// Oldest `ui.json` version this build still reads.
pub const MIN_UI_STATE_VERSION: u64 = 1;
pub const DIFF_PANEL_DEFAULT_WIDTH: f32 = 360.0;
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

/// The right-hand diff panel: collapsed by default until the user opens it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffPanelState {
    pub collapsed: bool,
    pub width: f32,
}

impl Default for DiffPanelState {
    fn default() -> Self {
        Self {
            collapsed: true,
            width: DIFF_PANEL_DEFAULT_WIDTH,
        }
    }
}

/// The parsed file when it is a readable version.
fn read_doc(dirs: &Dirs) -> Option<Value> {
    let text = fs::read_to_string(dirs.ui_state_file()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let version = v.get("version")?.as_u64()?;
    (MIN_UI_STATE_VERSION..=UI_STATE_VERSION)
        .contains(&version)
        .then_some(v)
}

fn read_panel(dirs: &Dirs, key: &str, default: (bool, f32)) -> (bool, f32) {
    let Some(p) = read_doc(dirs).and_then(|v| v.get(key).cloned()) else {
        return default;
    };
    (
        p.get("collapsed")
            .and_then(Value::as_bool)
            .unwrap_or(default.0),
        p.get("width")
            .and_then(Value::as_f64)
            .map_or(default.1, |w| clamp_sidebar_width(w as f32)),
    )
}

/// Writes `key` atomically, keeping any other keys already in the file. An older file is
/// upgraded to the current version.
fn write_key(dirs: &Dirs, key: &str, value: Value) -> Result<()> {
    let path = dirs.ui_state_file();
    let mut doc = read_doc(dirs).unwrap_or_else(|| json!({}));
    doc["version"] = json!(UI_STATE_VERSION);
    doc[key] = value;
    let text = serde_json::to_string_pretty(&doc).map_err(|e| Error::Serialize {
        what: "ui state",
        message: e.to_string(),
    })?;
    write_atomic(&path, text.as_bytes())
}

fn write_panel(dirs: &Dirs, key: &str, collapsed: bool, width: f32) -> Result<()> {
    let value = json!({
        "collapsed": collapsed,
        "width": f64::from(clamp_sidebar_width(width)),
    });
    write_key(dirs, key, value)
}

/// Only a document, diff or File tab is remembered: terminals are never restored.
fn is_remembered(spec: &TabSpec) -> bool {
    spec.doc.is_some() || spec.diff.is_some() || spec.file.is_some()
}

/// The document, diff and File tabs that were open, in order. Unreadable entries are skipped.
pub fn load_open_tabs(dirs: &Dirs) -> Vec<TabSpec> {
    let Some(Value::Array(tabs)) = read_doc(dirs).and_then(|v| v.get("tabs").cloned()) else {
        return Vec::new();
    };
    tabs.into_iter()
        .filter_map(|t| serde_json::from_value::<TabSpec>(t).ok())
        .filter(is_remembered)
        .collect()
}

/// Remembers the open document, diff and File tabs among `tabs`.
pub fn save_open_tabs<'a>(dirs: &Dirs, tabs: impl IntoIterator<Item = &'a TabSpec>) -> Result<()> {
    let tabs: Vec<&TabSpec> = tabs.into_iter().filter(|t| is_remembered(t)).collect();
    let value = serde_json::to_value(tabs).map_err(|e| Error::Serialize {
        what: "ui state",
        message: e.to_string(),
    })?;
    write_key(dirs, "tabs", value)
}

impl SidebarState {
    /// Reads the saved state. A missing, unreadable or unknown-version file gives the defaults.
    pub fn load(dirs: &Dirs) -> Self {
        let d = Self::default();
        let (collapsed, width) = read_panel(dirs, "sidebar", (d.collapsed, d.width));
        Self { collapsed, width }
    }

    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        write_panel(dirs, "sidebar", self.collapsed, self.width)
    }
}

impl DiffPanelState {
    pub fn load(dirs: &Dirs) -> Self {
        let d = Self::default();
        let (collapsed, width) = read_panel(dirs, "diff_panel", (d.collapsed, d.width));
        Self { collapsed, width }
    }

    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        write_panel(dirs, "diff_panel", self.collapsed, self.width)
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
        fs::write(d.ui_state_file(), r#"{"version":3,"future":{"a":1}}"#).unwrap();
        SidebarState::default().save(&d).unwrap();
        let v: Value =
            serde_json::from_str(&fs::read_to_string(d.ui_state_file()).unwrap()).unwrap();
        assert_eq!(v["future"]["a"], 1);
    }

    #[test]
    fn version_1_files_still_read_and_upgrade_on_save() {
        let (_t, d) = dirs();
        fs::create_dir_all(d.data_dir()).unwrap();
        fs::write(
            d.ui_state_file(),
            r#"{"version":1,"sidebar":{"collapsed":true,"width":410}}"#,
        )
        .unwrap();
        let s = SidebarState::load(&d);
        assert!(s.collapsed);
        assert_eq!(s.width, 410.0);
        // No diff panel in a version 1 file: its defaults (collapsed).
        assert_eq!(DiffPanelState::load(&d), DiffPanelState::default());
        assert!(DiffPanelState::default().collapsed);
        DiffPanelState {
            collapsed: false,
            width: 500.0,
        }
        .save(&d)
        .unwrap();
        let v: Value =
            serde_json::from_str(&fs::read_to_string(d.ui_state_file()).unwrap()).unwrap();
        assert_eq!(v["version"], UI_STATE_VERSION);
        // The sidebar entry survives the upgrade.
        assert_eq!(v["sidebar"]["width"], 410.0);
        assert_eq!(SidebarState::load(&d).width, 410.0);
        let p = DiffPanelState::load(&d);
        assert!(!p.collapsed);
        assert_eq!(p.width, 500.0);
    }

    #[test]
    fn diff_panel_width_is_clamped_and_saves_do_not_disturb_the_sidebar() {
        let (_t, d) = dirs();
        SidebarState {
            collapsed: false,
            width: 250.0,
        }
        .save(&d)
        .unwrap();
        DiffPanelState {
            collapsed: false,
            width: 9999.0,
        }
        .save(&d)
        .unwrap();
        assert_eq!(DiffPanelState::load(&d).width, SIDEBAR_MAX_WIDTH);
        assert_eq!(SidebarState::load(&d).width, 250.0);
    }

    #[test]
    fn only_document_diff_and_file_tabs_are_remembered() {
        let (_t, d) = dirs();
        assert!(load_open_tabs(&d).is_empty());
        let shell = TabSpec {
            title: "pwsh".into(),
            ..TabSpec::default()
        };
        let doc = TabSpec::document("/ws/doc.md", "doc");
        let diff = TabSpec::diff_tab(crate::layout::DiffTarget::session("s1", "a.txt"));
        let file = TabSpec::file_tab("/code/main.rs");
        assert_eq!(file.title, "main.rs");
        save_open_tabs(&d, [&shell, &doc, &diff, &file]).unwrap();
        assert_eq!(load_open_tabs(&d), [doc.clone(), diff, file]);
        // The panels' entries and the tabs do not disturb each other.
        SidebarState::default().save(&d).unwrap();
        assert_eq!(load_open_tabs(&d).len(), 3);
        // Bad entries are skipped one by one.
        fs::write(
            d.ui_state_file(),
            r#"{"version":3,"tabs":[5,{"title":"sh"},{"title":"doc","doc":"/ws/doc.md"}]}"#,
        )
        .unwrap();
        assert_eq!(load_open_tabs(&d), [doc]);
    }
}
