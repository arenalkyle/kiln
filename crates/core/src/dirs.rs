//! OS-standard config and local-data directories, with env overrides for tests and smoke runs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

pub const ENV_CONFIG_DIR: &str = "KILN_CONFIG_DIR";
pub const ENV_DATA_DIR: &str = "KILN_DATA_DIR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    config: PathBuf,
    data: PathBuf,
}

impl Dirs {
    /// Explicit directories (tests, smoke runs).
    pub fn new(config: impl Into<PathBuf>, data: impl Into<PathBuf>) -> Self {
        Self {
            config: config.into(),
            data: data.into(),
        }
    }

    /// Resolve from the process environment, falling back to the OS-standard dirs.
    pub fn resolve() -> Result<Self> {
        Self::resolve_with(|k| std::env::var_os(k))
    }

    /// Like [`Dirs::resolve`] with an injectable environment lookup.
    pub fn resolve_with(get: impl Fn(&str) -> Option<OsString>) -> Result<Self> {
        let non_empty = |k: &str| get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let config = non_empty(ENV_CONFIG_DIR);
        let data = non_empty(ENV_DATA_DIR);
        if let (Some(config), Some(data)) = (&config, &data) {
            return Ok(Self::new(config, data));
        }
        let os = directories::ProjectDirs::from("", "", "Kiln").ok_or(Error::NoHomeDir)?;
        Ok(Self {
            config: config.unwrap_or_else(|| os.config_dir().to_path_buf()),
            data: data.unwrap_or_else(|| os.data_local_dir().to_path_buf()),
        })
    }

    pub fn config_dir(&self) -> &Path {
        &self.config
    }

    /// Local app data: index, event log, snapshot metadata (later phases).
    pub fn data_dir(&self) -> &Path {
        &self.data
    }

    /// Pictures pasted into terminals: see `docs/FORMATS.md`, "Pasted pictures".
    pub fn pasted_dir(&self) -> PathBuf {
        self.data.join("pasted")
    }

    /// Before and after pictures, one folder per Session: see `docs/FORMATS.md`, "Page
    /// screenshots".
    pub fn page_shots_root(&self) -> PathBuf {
        self.data.join("page-shots")
    }

    pub fn page_shots_dir(&self, session: &str) -> PathBuf {
        self.page_shots_root().join(session)
    }

    /// Recovery copies of unsaved edits, see `docs/FORMATS.md`.
    pub fn recovery_dir(&self) -> PathBuf {
        self.data.join("recovery")
    }

    /// Search indexes, one per Workspace: see `docs/FORMATS.md`, "Search index".
    pub fn search_dir(&self) -> PathBuf {
        self.data.join("search")
    }

    /// Session event spool: one `<session id>.jsonl` per Session, see `docs/FORMATS.md`.
    pub fn events_dir(&self) -> PathBuf {
        self.data.join("events")
    }

    /// Primers written before a Session starts: `<session id>.md`, read by the hook at
    /// `SessionStart`. See `docs/FORMATS.md`, "Primer file".
    pub fn primers_dir(&self) -> PathBuf {
        self.data.join("primers")
    }

    /// What is open now, for "Restore last Sessions": see `docs/FORMATS.md`, "Restore file".
    pub fn restore_file(&self) -> PathBuf {
        self.data.join("restore.json")
    }

    /// The previous run's [`Self::restore_file`], which is what is offered.
    pub fn restore_last_file(&self) -> PathBuf {
        self.data.join("restore-last.json")
    }

    /// Cards store (append-only): see `docs/FORMATS.md`, "Cards".
    pub fn cards_file(&self) -> PathBuf {
        self.data.join("cards.jsonl")
    }

    /// Review log (append-only): see `docs/FORMATS.md`, "Review log".
    pub fn reviews_file(&self) -> PathBuf {
        self.data.join("reviews.jsonl")
    }

    /// Accepted findings waiting for or done with delivery (append-only): see
    /// `docs/FORMATS.md`, "Deliveries".
    pub fn deliveries_file(&self) -> PathBuf {
        self.data.join("deliveries.jsonl")
    }

    /// One folder per review run (prompt, schema, raw output): `<review id>/`.
    pub fn reviews_dir(&self) -> PathBuf {
        self.data.join("reviews")
    }

    /// Per-Ticket viewing preferences (result cards): see `docs/FORMATS.md`, "Ticket prefs file".
    pub fn ticket_prefs_file(&self) -> PathBuf {
        self.data.join("ticket_prefs.json")
    }

    /// When each catch-up brief was last viewed: see `docs/FORMATS.md`, "Catch-up file".
    pub fn catchup_file(&self) -> PathBuf {
        self.data.join("catchup.json")
    }

    /// The latest statusline input of each Session, written by `kiln-hook statusline`: see
    /// `docs/FORMATS.md`, "Statusline snapshots".
    pub fn statusline_dir(&self) -> PathBuf {
        self.data.join("statusline")
    }

    /// Token usage cache: see `docs/FORMATS.md`, "Usage file".
    pub fn usage_file(&self) -> PathBuf {
        self.data.join("usage.json")
    }

    /// Small UI state (sidebar width and collapsed flag): see `docs/FORMATS.md`, "UI state file".
    pub fn ui_state_file(&self) -> PathBuf {
        self.data.join("ui.json")
    }

    /// Kiln-generated agent files (the Claude Code `--settings` file).
    pub fn agent_dir(&self) -> PathBuf {
        self.data.join("agent")
    }

    /// Held by the one Kiln of this data folder: see `docs/FORMATS.md`, "Instance file".
    pub fn instance_lock_file(&self) -> PathBuf {
        self.data.join("instance.lock")
    }

    /// Where a second start finds the first: see `docs/FORMATS.md`, "Instance file".
    pub fn instance_file(&self) -> PathBuf {
        self.data.join("instance.json")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.toml")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_overrides_win() {
        let d = Dirs::resolve_with(|k| match k {
            ENV_CONFIG_DIR => Some("/tmp/c".into()),
            ENV_DATA_DIR => Some("/tmp/d".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(d.config_dir(), Path::new("/tmp/c"));
        assert_eq!(d.data_dir(), Path::new("/tmp/d"));
        assert_eq!(d.settings_file(), Path::new("/tmp/c").join("settings.toml"));
    }

    #[test]
    fn partial_override_falls_back_for_the_other() {
        let d = Dirs::resolve_with(|k| (k == ENV_CONFIG_DIR).then(|| "/tmp/c".into())).unwrap();
        assert_eq!(d.config_dir(), Path::new("/tmp/c"));
        assert_ne!(d.data_dir(), Path::new("/tmp/c"));
        assert!(!d.data_dir().as_os_str().is_empty());
    }

    #[test]
    fn os_default_ends_in_kiln() {
        let d = Dirs::resolve_with(|_| None).unwrap();
        let name = |p: &Path| p.to_string_lossy().to_lowercase();
        assert!(name(d.config_dir()).contains("kiln"));
        assert!(name(d.data_dir()).contains("kiln"));
    }
}
