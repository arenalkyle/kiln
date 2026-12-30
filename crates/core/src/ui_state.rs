//! `ui.json`: small UI state kept in local app data (docs/FORMATS.md, "UI state file").
//! The main window's size and position, the ticket and diff sidebars' width and collapsed flag,
//! and the open document, diff and File tabs. Never holds anything that only lives here and
//! matters: losing the file resets the window and sidebars to their defaults and opens no tabs.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::layout::TabSpec;
use crate::settings::write_atomic;

/// Current `ui.json` format version (2 added the diff panel, 3 the open tabs, 4 File tabs,
/// 5 renamed `diff_panel` to `diff_sidebar` and added the window, 6 added the panel widths and the
/// Diff wrap choice). A key that only adds to the file
/// needs no new version: unknown keys are kept, and an older build ignores a newer version.
pub const UI_STATE_VERSION: u64 = 6;
/// Oldest `ui.json` version this build still reads.
pub const MIN_UI_STATE_VERSION: u64 = 1;
pub const DIFF_SIDEBAR_DEFAULT_WIDTH: f32 = 360.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 200.0;
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 300.0;
const SIDE_PANEL_DEFAULT_WIDTH: f32 = 320.0;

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

fn floored_width(width: f32) -> f32 {
    if width.is_finite() {
        width.max(SIDEBAR_MIN_WIDTH)
    } else {
        SIDEBAR_DEFAULT_WIDTH
    }
}

/// The right-hand diff sidebar: collapsed by default until the user opens it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffSidebarState {
    pub collapsed: bool,
    pub width: f32,
}

impl Default for DiffSidebarState {
    fn default() -> Self {
        Self {
            collapsed: true,
            width: DIFF_SIDEBAR_DEFAULT_WIDTH,
        }
    }
}

/// The parsed file when it is a readable version.
fn read_doc(dirs: &Dirs) -> Option<Value> {
    let text = fs::read_to_string(dirs.ui_state_file()).ok()?;
    let mut v: Value = serde_json::from_str(&text).ok()?;
    let version = v.get("version")?.as_u64()?;
    if !(MIN_UI_STATE_VERSION..=UI_STATE_VERSION).contains(&version) {
        return None;
    }
    if version < 5
        && let Some(map) = v.as_object_mut()
        && let Some(diff) = map.remove("diff_panel")
    {
        map.insert("diff_sidebar".to_owned(), diff);
    }
    Some(v)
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
            .map_or(default.1, |w| floored_width(w as f32)),
    )
}

/// Writes `key` atomically, keeping any other keys already in the file. An older file is
/// upgraded to the current version; a newer one is left as it is.
fn write_key(dirs: &Dirs, key: &str, value: Value) -> Result<()> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let path = dirs.ui_state_file();
    let newer = fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("version")?.as_u64())
        .is_some_and(|v| v > UI_STATE_VERSION);
    if newer {
        return Err(Error::NewerUiState(path));
    }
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
        "width": f64::from(floored_width(width)),
    });
    write_key(dirs, key, value)
}

/// Smallest main window that is restored.
pub const WINDOW_MIN_SIZE: (f32, f32) = (480.0, 320.0);
/// Room kept above a moved window for its title bar.
const TITLE_BAR: f32 = 32.0;
/// A saved window with less than this showing on every display is centred instead.
const VISIBLE_MIN: (f32, f32) = (100.0, 50.0);

/// The main window as last seen: its restored (not maximised) bounds in GPUI's logical pixels,
/// and the display they are on.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    /// GPUI's stable display ID; `None` where the platform has none.
    pub display: Option<String>,
}

/// One connected display's usable area, in the same pixels as [`WindowState`].
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub id: Option<String>,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// How a platform places displays and windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coordinates {
    /// One space across all displays (Windows, X11).
    Global,
    /// Each display's own space: GPUI 0.3.0 on macOS reports window and display bounds from
    /// the top left of the display they are on, so positions on two displays do not compare.
    PerDisplay,
}

impl Coordinates {
    pub fn native() -> Self {
        if cfg!(target_os = "macos") {
            Self::PerDisplay
        } else {
            Self::Global
        }
    }
}

impl Display {
    /// How much of `w` shows on this display.
    fn overlap(&self, w: &WindowState) -> (f32, f32) {
        let x = (w.x + w.width).min(self.x + self.width) - w.x.max(self.x);
        let y = (w.y + w.height).min(self.y + self.height) - w.y.max(self.y);
        (x.max(0.0), y.max(0.0))
    }
}

impl WindowState {
    pub fn load(dirs: &Dirs) -> Option<Self> {
        let v = read_doc(dirs)?;
        let w = v.get("window")?;
        let n = |key: &str| {
            let n = w.get(key)?.as_f64()? as f32;
            n.is_finite().then_some(n)
        };
        Some(Self {
            x: n("x")?,
            y: n("y")?,
            width: n("width")?,
            height: n("height")?,
            maximized: w.get("maximized").and_then(Value::as_bool).unwrap_or(false),
            display: w.get("display").and_then(Value::as_str).map(str::to_owned),
        })
    }

    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        let value = json!({
            "x": f64::from(self.x),
            "y": f64::from(self.y),
            "width": f64::from(self.width),
            "height": f64::from(self.height),
            "maximized": self.maximized,
            "display": self.display,
        });
        write_key(dirs, "window", value)
    }

    /// Makes the saved window safe to open on `displays` (the primary one first): on its own
    /// display (else the one showing most of it), no larger than it and wholly inside it; centred
    /// on the primary display when too little of it would show anywhere. Returns the window and
    /// the index of its display (`None` when no display is known).
    ///
    /// With [`Coordinates::PerDisplay`] the position is only meaningful on the window's own
    /// display, so it never moves to another while that one is connected, and goes to the
    /// primary one when it is not.
    pub fn fit(&self, displays: &[Display], coords: Coordinates) -> (Self, Option<usize>) {
        let mut out = self.clone();
        out.width = out.width.max(WINDOW_MIN_SIZE.0);
        out.height = out.height.max(WINDOW_MIN_SIZE.1);
        let visible = |d: &Display| {
            let (x, y) = d.overlap(&out);
            x >= VISIBLE_MIN.0 && y >= VISIBLE_MIN.1
        };
        let area = |d: &Display| {
            let (x, y) = d.overlap(&out);
            x * y
        };
        let own = out
            .display
            .as_ref()
            .and_then(|id| displays.iter().position(|d| d.id.as_ref() == Some(id)));
        let found = own
            .filter(|i| visible(&displays[*i]))
            .or_else(|| match coords {
                Coordinates::Global => (0..displays.len())
                    .filter(|i| visible(&displays[*i]))
                    .max_by(|a, b| area(&displays[*a]).total_cmp(&area(&displays[*b]))),
                Coordinates::PerDisplay => {
                    (own.is_none() && displays.first().is_some_and(&visible)).then_some(0)
                }
            });
        let Some(index) = found.or(own).or((!displays.is_empty()).then_some(0)) else {
            return (out, None);
        };
        let d = &displays[index];
        out.display = d.id.clone();
        out.width = out.width.min(d.width);
        out.height = out.height.min(d.height);
        let inside = out.x >= d.x
            && out.y >= d.y
            && out.x + out.width <= d.x + d.width
            && out.y + out.height <= d.y + d.height;
        if found.is_none() {
            out.x = d.x + (d.width - out.width) / 2.0;
            out.y = d.y + (d.height - out.height) / 2.0;
        } else if !inside {
            out.height = out.height.min(d.height - TITLE_BAR);
            out.x = out.x.min(d.x + d.width - out.width).max(d.x);
            out.y = out.y.min(d.y + d.height - out.height).max(d.y + TITLE_BAR);
        }
        (out, Some(index))
    }
}

/// Splits the remembered tabs into those to reopen now and those kept for later: with Tickets
/// off, Working Doc and graph tabs are held back (and stay remembered). Tabs whose file is gone
/// are dropped.
pub fn restorable_tabs(tabs: Vec<TabSpec>, tickets: bool) -> (Vec<TabSpec>, Vec<TabSpec>) {
    let there = |p: Option<&Path>| p.is_none_or(Path::is_file);
    tabs.into_iter()
        .filter(|t| there(t.doc.as_deref()) && there(t.file.as_deref()))
        .partition(|t| tickets || (t.doc.is_none() && t.graph.is_none()))
}

/// Only a document, diff, File or graph tab is remembered here: terminals are kept in `restore.json` and
/// come back on request only (ADR-0017).
fn is_remembered(spec: &TabSpec) -> bool {
    spec.is_viewer()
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

/// Whether diff tabs show two columns. One unless the user chose otherwise.
pub fn load_split_diff(dirs: &Dirs) -> bool {
    read_doc(dirs)
        .and_then(|v| v.get("split_diff").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn save_split_diff(dirs: &Dirs, split: bool) -> Result<()> {
    write_key(dirs, "split_diff", json!(split))
}

pub fn load_diff_wrap(dirs: &Dirs) -> bool {
    read_doc(dirs)
        .and_then(|v| v.get("diff_wrap").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub fn save_diff_wrap(dirs: &Dirs, wrap: bool) -> Result<()> {
    write_key(dirs, "diff_wrap", json!(wrap))
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelWidths(pub BTreeMap<String, (f32, f32)>);

impl PanelWidths {
    pub fn load(dirs: &Dirs) -> Self {
        let mut widths: BTreeMap<String, (f32, f32)> = read_doc(dirs)
            .as_ref()
            .and_then(|v| v.get("panel_widths")?.as_object())
            .into_iter()
            .flatten()
            .filter_map(|(name, pair)| Some((name.clone(), read_share(pair)?)))
            .collect();
        for (name, width) in [
            ("tickets", SidebarState::load(dirs).width),
            ("diff", DiffSidebarState::load(dirs).width),
            ("todo", SIDE_PANEL_DEFAULT_WIDTH),
            ("ghosts", SIDE_PANEL_DEFAULT_WIDTH),
            ("plan", SIDE_PANEL_DEFAULT_WIDTH),
        ] {
            widths.entry(name.to_owned()).or_insert((width, width));
        }
        Self(widths)
    }

    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        let value: serde_json::Map<String, Value> = self
            .0
            .iter()
            .filter(|(_, (width, had))| width.is_finite() && had.is_finite())
            .map(|(name, &(width, had))| {
                let pair = [width, had].map(|w| f64::from(floored_width(w)));
                (name.clone(), json!(pair))
            })
            .collect();
        write_key(dirs, "panel_widths", Value::Object(value))
    }
}

fn read_share(pair: &Value) -> Option<(f32, f32)> {
    let [width, had] = pair.as_array()?.as_slice() else {
        return None;
    };
    let number = |v: &Value| {
        let n = v.as_f64()? as f32;
        n.is_finite().then(|| floored_width(n))
    };
    Some((number(width)?, number(had)?))
}

/// The names of the main window's panels, the one opened longest ago first; empty when unknown.
pub fn load_panel_order(dirs: &Dirs) -> Vec<String> {
    read_doc(dirs)
        .and_then(|v| {
            let names = v.get("panel_order")?.as_array()?;
            Some(
                names
                    .iter()
                    .filter_map(|n| n.as_str().map(str::to_owned))
                    .collect(),
            )
        })
        .unwrap_or_default()
}

pub fn save_panel_order(dirs: &Dirs, names: &[&str]) -> Result<()> {
    write_key(dirs, "panel_order", json!(names))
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

impl DiffSidebarState {
    pub fn load(dirs: &Dirs) -> Self {
        let d = Self::default();
        let (collapsed, width) = read_panel(dirs, "diff_sidebar", (d.collapsed, d.width));
        Self { collapsed, width }
    }

    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        write_panel(dirs, "diff_sidebar", self.collapsed, self.width)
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
    fn writes_from_many_threads_keep_every_key() {
        let (_t, d) = dirs();
        write_key(&d, "first", json!(0)).unwrap();
        std::thread::scope(|s| {
            let writers: Vec<_> = (0..8)
                .map(|n| {
                    let d = &d;
                    s.spawn(move || {
                        for i in 0..25 {
                            write_key(d, &format!("key{n}"), json!(i)).unwrap();
                        }
                    })
                })
                .collect();
            while !writers.iter().all(|w| w.is_finished()) {
                let text = fs::read_to_string(d.ui_state_file()).unwrap();
                serde_json::from_str::<Value>(&text).unwrap();
            }
        });
        let doc = read_doc(&d).unwrap();
        assert_eq!(doc["first"], json!(0));
        for n in 0..8 {
            assert_eq!(doc[format!("key{n}")], json!(24), "key{n}");
        }
    }

    #[test]
    fn missing_file_gives_defaults() {
        let (_t, d) = dirs();
        assert_eq!(SidebarState::load(&d), SidebarState::default());
    }

    #[test]
    fn the_panel_order_round_trips_beside_the_widths() {
        let (_t, d) = dirs();
        assert!(load_panel_order(&d).is_empty());
        SidebarState::default().save(&d).unwrap();
        save_panel_order(&d, &["diff", "tickets"]).unwrap();
        assert_eq!(load_panel_order(&d), ["diff", "tickets"]);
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
        assert_eq!(SidebarState::load(&d).width, 5000.0);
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
    fn a_newer_file_is_never_overwritten() {
        let (_t, d) = dirs();
        fs::create_dir_all(d.data_dir()).unwrap();
        let newer = r#"{"version":7,"tabs":[],"sidebar":{"width":400}}"#;
        fs::write(d.ui_state_file(), newer).unwrap();
        assert!(SidebarState::default().save(&d).is_err());
        assert!(save_split_diff(&d, true).is_err());
        assert_eq!(fs::read_to_string(d.ui_state_file()).unwrap(), newer);
    }

    /// At `assert_eq!(DiffSidebarState::load(&d), …`: No diff sidebar in a version 1 file: its
    /// defaults (collapsed).
    ///
    /// At `assert_eq!(v["sidebar"]["width"], 410.0);`: The sidebar entry survives the upgrade.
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
        assert_eq!(DiffSidebarState::load(&d), DiffSidebarState::default());
        assert!(DiffSidebarState::default().collapsed);
        DiffSidebarState {
            collapsed: false,
            width: 500.0,
        }
        .save(&d)
        .unwrap();
        let v: Value =
            serde_json::from_str(&fs::read_to_string(d.ui_state_file()).unwrap()).unwrap();
        assert_eq!(v["version"], UI_STATE_VERSION);
        assert_eq!(v["sidebar"]["width"], 410.0);
        assert_eq!(SidebarState::load(&d).width, 410.0);
        let p = DiffSidebarState::load(&d);
        assert!(!p.collapsed);
        assert_eq!(p.width, 500.0);
    }

    #[test]
    fn diff_sidebar_width_is_clamped_and_saves_do_not_disturb_the_sidebar() {
        let (_t, d) = dirs();
        SidebarState {
            collapsed: false,
            width: 250.0,
        }
        .save(&d)
        .unwrap();
        DiffSidebarState {
            collapsed: false,
            width: 9999.0,
        }
        .save(&d)
        .unwrap();
        assert_eq!(DiffSidebarState::load(&d).width, 9999.0);
        assert_eq!(SidebarState::load(&d).width, 250.0);
    }

    /// At `SidebarState::default().save(&d).unwrap();`: The panels' entries and the tabs do not
    /// disturb each other.
    ///
    /// At `fs::write`: Bad entries are skipped one by one.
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
        SidebarState::default().save(&d).unwrap();
        assert_eq!(load_open_tabs(&d).len(), 3);
        fs::write(
            d.ui_state_file(),
            r#"{"version":3,"tabs":[5,{"title":"sh"},{"title":"doc","doc":"/ws/doc.md"}]}"#,
        )
        .unwrap();
        assert_eq!(load_open_tabs(&d), [doc]);
    }

    #[test]
    fn the_diff_columns_are_remembered_and_a_file_without_them_has_one() {
        let (_t, d) = dirs();
        fs::create_dir_all(d.data_dir()).unwrap();
        fs::write(
            d.ui_state_file(),
            r#"{"version":5,"sidebar":{"width":250}}"#,
        )
        .unwrap();
        assert!(!load_split_diff(&d));
        save_split_diff(&d, true).unwrap();
        assert!(load_split_diff(&d));
        assert_eq!(SidebarState::load(&d).width, 250.0);
    }

    fn widths(entries: &[(&str, f32)]) -> PanelWidths {
        PanelWidths(
            entries
                .iter()
                .map(|&(name, w)| (name.to_owned(), (w, w)))
                .collect(),
        )
    }

    #[test]
    fn older_ui_files_load_and_keep_a_wide_panel() {
        let (_t, d) = dirs();
        assert_eq!(
            PanelWidths::load(&d),
            widths(&[
                ("tickets", 300.0),
                ("diff", 360.0),
                ("todo", 320.0),
                ("ghosts", 320.0),
                ("plan", 320.0)
            ])
        );
        fs::create_dir_all(d.data_dir()).unwrap();
        for version in 1..=5 {
            let mut doc =
                json!({ "version": version, "sidebar": { "collapsed": true, "width": 640 } });
            let diff = match version {
                1 => 360.0,
                _ => 480.0,
            };
            if version > 1 {
                let key = if version < 5 {
                    "diff_panel"
                } else {
                    "diff_sidebar"
                };
                doc[key] = json!({ "collapsed": false, "width": 480 });
            }
            fs::write(d.ui_state_file(), doc.to_string()).unwrap();
            assert_eq!(
                PanelWidths::load(&d),
                widths(&[
                    ("tickets", 640.0),
                    ("diff", diff),
                    ("todo", 320.0),
                    ("ghosts", 320.0),
                    ("plan", 320.0)
                ]),
                "version {version}"
            );
        }
    }

    #[test]
    fn widths_and_wrap_survive_a_restart() {
        let (_t, d) = dirs();
        assert!(!load_diff_wrap(&d));
        let mut saved = PanelWidths::load(&d);
        saved.0.insert("diff".to_owned(), (960.0, 1200.0));
        saved.save(&d).unwrap();
        save_diff_wrap(&d, true).unwrap();
        assert_eq!(PanelWidths::load(&d).0.get("diff"), Some(&(960.0, 1200.0)));
        assert_eq!(PanelWidths::load(&d), saved);
        assert!(load_diff_wrap(&d));
        let v: Value =
            serde_json::from_str(&fs::read_to_string(d.ui_state_file()).unwrap()).unwrap();
        assert_eq!(v["version"], 6);
    }

    /// At `SidebarState::default().save(&d).unwrap();`: Any save upgrades the file and renames the
    /// key.
    #[test]
    fn version_4_diff_panel_becomes_the_diff_sidebar() {
        let (_t, d) = dirs();
        fs::create_dir_all(d.data_dir()).unwrap();
        fs::write(
            d.ui_state_file(),
            r#"{"version":4,"diff_panel":{"collapsed":false,"width":480}}"#,
        )
        .unwrap();
        let s = DiffSidebarState::load(&d);
        assert_eq!((s.collapsed, s.width), (false, 480.0));
        SidebarState::default().save(&d).unwrap();
        let v: Value =
            serde_json::from_str(&fs::read_to_string(d.ui_state_file()).unwrap()).unwrap();
        assert_eq!(v["version"], UI_STATE_VERSION);
        assert!(v.get("diff_panel").is_none());
        assert_eq!(v["diff_sidebar"]["width"], 480.0);
        assert_eq!(DiffSidebarState::load(&d), s);
    }

    fn window(x: f32, y: f32, width: f32, height: f32) -> WindowState {
        WindowState {
            x,
            y,
            width,
            height,
            maximized: false,
            display: None,
        }
    }

    fn display(id: &str, x: f32, width: f32, height: f32) -> Display {
        Display {
            id: Some(id.into()),
            x,
            y: 0.0,
            width,
            height,
        }
    }

    fn rect(w: &WindowState) -> (f32, f32, f32, f32) {
        (w.x, w.y, w.width, w.height)
    }

    #[test]
    fn window_round_trips() {
        let (_t, d) = dirs();
        assert_eq!(WindowState::load(&d), None);
        let w = WindowState {
            maximized: true,
            display: Some("a".into()),
            ..window(10.0, 40.0, 900.0, 600.0)
        };
        w.save(&d).unwrap();
        assert_eq!(WindowState::load(&d), Some(w));
    }

    #[test]
    fn a_window_that_fits_is_left_alone() {
        let screens = [
            display("a", 0.0, 1920.0, 1040.0),
            display("b", 1920.0, 1280.0, 1000.0),
        ];
        let (w, at) = window(2000.0, 0.0, 900.0, 600.0).fit(&screens, Coordinates::Global);
        assert_eq!((rect(&w), at), ((2000.0, 0.0, 900.0, 600.0), Some(1)));
        assert_eq!(w.display.as_deref(), Some("b"));
    }

    /// At `let (w, _) = window(1500.0, 800.0, 900.0, …`: Hanging off the right and bottom: moved
    /// inside.
    ///
    /// At `let (w, at) = window(5000.0, 100.0, 900.0, …`: On an unplugged monitor: centred on the
    /// primary one.
    ///
    /// At `let (w, _) = window(-10.0, -10.0, 4000.0, …`: Larger than the display, and too small.
    ///
    /// At `assert_eq!`: No display is known: only the size is checked.
    #[test]
    fn a_window_partly_or_wholly_off_screen_is_brought_back() {
        let screens = [display("a", 0.0, 1920.0, 1040.0)];
        let (w, _) = window(1500.0, 800.0, 900.0, 600.0).fit(&screens, Coordinates::Global);
        assert_eq!(rect(&w), (1020.0, 440.0, 900.0, 600.0));
        let (w, at) = window(5000.0, 100.0, 900.0, 600.0).fit(&screens, Coordinates::Global);
        assert_eq!((rect(&w), at), ((510.0, 220.0, 900.0, 600.0), Some(0)));
        let (w, _) = window(-10.0, -10.0, 4000.0, 3000.0).fit(&screens, Coordinates::Global);
        assert_eq!(rect(&w), (0.0, 32.0, 1920.0, 1008.0));
        let (w, _) = window(100.0, 100.0, 1.0, 1.0).fit(&screens, Coordinates::Global);
        assert_eq!((w.width, w.height), WINDOW_MIN_SIZE);
        assert_eq!(
            window(5.0, 5.0, 900.0, 600.0)
                .fit(&[], Coordinates::Global)
                .1,
            None
        );
    }

    /// At `let screens =`: As macOS reports them: every display starts at its own top left.
    ///
    /// At `assert_eq!`: On the second display, past the first one's width: left alone.
    ///
    /// At `assert_eq!`: Its display shrank: centred there, not moved to a display where x happens
    /// to fit.
    ///
    /// At `assert_eq!`: Unplugged: the primary display, at the same place or centred.
    #[test]
    fn per_display_coordinates_keep_the_window_on_its_own_display() {
        let screens = [
            display("a", 0.0, 1440.0, 875.0),
            display("b", 0.0, 2560.0, 1415.0),
        ];
        let on = |id: &str, x: f32| WindowState {
            display: Some(id.into()),
            ..window(x, 100.0, 900.0, 600.0)
        };
        let fit = |w: WindowState, screens: &[Display]| {
            let (w, at) = w.fit(screens, Coordinates::PerDisplay);
            (rect(&w), at)
        };
        assert_eq!(
            fit(on("b", 1600.0), &screens),
            ((1600.0, 100.0, 900.0, 600.0), Some(1))
        );
        assert_eq!(
            fit(on("a", 1600.0), &screens),
            ((270.0, 137.5, 900.0, 600.0), Some(0))
        );
        assert_eq!(
            fit(on("gone", 100.0), &screens),
            ((100.0, 100.0, 900.0, 600.0), Some(0))
        );
        assert_eq!(
            fit(on("gone", 1600.0), &screens),
            ((270.0, 137.5, 900.0, 600.0), Some(0))
        );
    }

    #[test]
    fn missing_files_are_skipped_and_working_docs_wait_for_tickets() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("a.md");
        fs::write(&file, "x").unwrap();
        let doc = TabSpec::document(&file, "doc");
        let code = TabSpec::file_tab(&file);
        let tabs = vec![
            doc.clone(),
            code.clone(),
            TabSpec::file_tab(t.path().join("gone.rs")),
            TabSpec::document(t.path().join("gone.md"), "gone"),
        ];
        assert_eq!(
            restorable_tabs(tabs.clone(), true),
            (vec![doc.clone(), code.clone()], vec![])
        );
        assert_eq!(restorable_tabs(tabs, false), (vec![code], vec![doc]));
    }
}
