//! `ticket_prefs.json`: per-Ticket viewing preferences kept in local app data (docs/FORMATS.md,
//! "Ticket prefs file"). Today that is the "Result cards" toggle. It is a preference of this
//! machine, not part of the Ticket, so it never touches the Ticket file. Losing the file turns
//! every toggle off.

use std::fs;

use serde_json::{Value, json};

use crate::dirs::Dirs;
use crate::error::{Error, Result};
use crate::index::workspace_hash;
use crate::settings::write_atomic;
use crate::workspace::Workspace;

/// Current file format version.
pub const PREFS_VERSION: u64 = 1;

/// The parsed file. Unknown keys survive a write.
#[derive(Debug, Clone, PartialEq)]
pub struct TicketPrefs {
    doc: Value,
}

impl Default for TicketPrefs {
    fn default() -> Self {
        Self {
            doc: json!({"v": PREFS_VERSION, "workspaces": {}}),
        }
    }
}

/// Ticket and External ticket IDs compare case-insensitively.
fn key(id: &str) -> String {
    id.trim().to_lowercase()
}

impl TicketPrefs {
    /// Reads the file. A missing, unreadable or other-version file gives the defaults (every
    /// toggle off).
    pub fn load(dirs: &Dirs) -> Self {
        let parsed = fs::read_to_string(dirs.ticket_prefs_file())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .filter(|v| v.get("v").and_then(Value::as_u64) == Some(PREFS_VERSION))
            .filter(|v| v.get("workspaces").is_some_and(Value::is_object));
        parsed.map_or_else(Self::default, |doc| Self { doc })
    }

    /// Whether result cards are on for the Ticket or External ticket `id` of `ws`.
    pub fn result_cards(&self, ws: &Workspace, id: &str) -> bool {
        self.doc
            .get("workspaces")
            .and_then(|w| w.get(workspace_hash(ws)))
            .and_then(|t| t.get(key(id)))
            .and_then(|p| p.get("result_cards"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// The `created` time of the Ticket the user let a Ghost work on (ADR-0020); see
    /// [`crate::ticket::is_agent_ready`].
    pub(crate) fn agent_ready(&self, ws: &Workspace, id: &str) -> Option<&str> {
        self.doc
            .get("workspaces")?
            .get(workspace_hash(ws))?
            .get(key(id))?
            .get("agent_ready")?
            .as_str()
    }

    /// Records or clears the user's yes in memory.
    pub(crate) fn set_agent_ready(&mut self, ws: &Workspace, id: &str, created: Option<&str>) {
        if let Some(pref) = self.entry(ws, id) {
            pref["agent_ready"] = json!(created);
        }
    }

    /// Sets the toggle in memory.
    pub fn set_result_cards(&mut self, ws: &Workspace, id: &str, on: bool) {
        if let Some(pref) = self.entry(ws, id) {
            pref["result_cards"] = json!(on);
        }
    }

    /// The object of the Ticket `id`, made when missing.
    fn entry(&mut self, ws: &Workspace, id: &str) -> Option<&mut Value> {
        if !self.doc.get("workspaces").is_some_and(Value::is_object) {
            *self = Self::default();
        }
        let workspaces = self
            .doc
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)?;
        let tickets = workspaces
            .entry(workspace_hash(ws))
            .or_insert_with(|| json!({}));
        if !tickets.is_object() {
            *tickets = json!({});
        }
        let pref = tickets
            .as_object_mut()?
            .entry(key(id))
            .or_insert_with(|| json!({}));
        if !pref.is_object() {
            *pref = json!({});
        }
        Some(pref)
    }

    pub fn save(&self, dirs: &Dirs) -> Result<()> {
        let text = serde_json::to_string_pretty(&self.doc).map_err(|e| Error::Serialize {
            what: "ticket prefs",
            message: e.to_string(),
        })?;
        write_atomic(&dirs.ticket_prefs_file(), text.as_bytes())
    }
}

/// Turns result cards on or off for one Ticket (read, change, write).
pub fn set_result_cards(dirs: &Dirs, ws: &Workspace, id: &str, on: bool) -> Result<()> {
    let mut prefs = TicketPrefs::load(dirs);
    prefs.set_result_cards(ws, id, on);
    prefs.save(dirs)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn env() -> (tempfile::TempDir, Workspace, Dirs) {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Workspace::init(tmp.path().join("ws"), "kiln").unwrap();
        let dirs = Dirs::new(tmp.path().join("config"), tmp.path().join("data"));
        (tmp, ws, dirs)
    }

    #[test]
    fn a_missing_file_means_everything_off_and_a_write_creates_it() {
        let (_t, ws, dirs) = env();
        assert!(!dirs.ticket_prefs_file().exists());
        assert!(!TicketPrefs::load(&dirs).result_cards(&ws, "kiln-1"));
        set_result_cards(&dirs, &ws, "kiln-1", true).unwrap();
        let prefs = TicketPrefs::load(&dirs);
        assert!(
            prefs.result_cards(&ws, "KILN-1"),
            "ids compare ignoring case"
        );
        assert!(!prefs.result_cards(&ws, "kiln-2"));
        let v: Value =
            serde_json::from_str(&fs::read_to_string(dirs.ticket_prefs_file()).unwrap()).unwrap();
        assert_eq!(v["v"], 1);
        assert_eq!(
            v["workspaces"][workspace_hash(&ws)]["kiln-1"]["result_cards"],
            true
        );
        set_result_cards(&dirs, &ws, "kiln-1", false).unwrap();
        assert!(!TicketPrefs::load(&dirs).result_cards(&ws, "kiln-1"));
    }

    #[test]
    fn other_workspaces_and_unknown_keys_survive_a_write() {
        let (_t, ws, dirs) = env();
        fs::create_dir_all(dirs.data_dir()).unwrap();
        fs::write(
            dirs.ticket_prefs_file(),
            r#"{"v":1,"future":7,"workspaces":{"other":{"kiln-9":{"result_cards":true,"x":1}}}}"#,
        )
        .unwrap();
        set_result_cards(&dirs, &ws, "UX-5", true).unwrap();
        let v: Value =
            serde_json::from_str(&fs::read_to_string(dirs.ticket_prefs_file()).unwrap()).unwrap();
        assert_eq!(v["future"], 7);
        assert_eq!(v["workspaces"]["other"]["kiln-9"]["x"], 1);
        assert_eq!(
            v["workspaces"][workspace_hash(&ws)]["ux-5"]["result_cards"],
            true
        );
    }

    #[test]
    fn an_unreadable_or_other_version_file_is_replaced() {
        let (_t, ws, dirs) = env();
        fs::create_dir_all(dirs.data_dir()).unwrap();
        for bad in ["not json", r#"{"v":2,"workspaces":{}}"#, r#"{"v":1}"#] {
            fs::write(dirs.ticket_prefs_file(), bad).unwrap();
            assert!(!TicketPrefs::load(&dirs).result_cards(&ws, "kiln-1"));
            set_result_cards(&dirs, &ws, "kiln-1", true).unwrap();
            assert!(TicketPrefs::load(&dirs).result_cards(&ws, "kiln-1"));
        }
    }
}
